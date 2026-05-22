//! Redaction: black out text regions in an image, and write the redaction back into a
//! DICOM's pixel data.

use crate::types::TextBox;
use image::{DynamicImage, GenericImage, GenericImageView, Rgba};

/// Black out the axis-aligned bounding box of each region on an image (in place).
pub fn redact_image(image: &mut DynamicImage, boxes: &[TextBox]) {
    let (w, h) = image.dimensions();
    let black = Rgba([0, 0, 0, 255]);
    for b in boxes {
        let (x0, y0, x1, y1) = b.aabb(w, h);
        for y in y0..y1 {
            for x in x0..x1 {
                image.put_pixel(x, y, black);
            }
        }
    }
}

#[cfg(feature = "dicom")]
pub use dicom_impl::{redact_dicom_pixels, RedactError};

#[cfg(feature = "dicom")]
mod dicom_impl {
    use crate::types::TextBox;
    use dicom_core::value::{PrimitiveValue, Value};
    use dicom_core::DataElement;
    use dicom_dictionary_std::tags;
    use dicom_object::{FileDicomObject, InMemDicomObject};
    use thiserror::Error;

    #[derive(Debug, Error)]
    pub enum RedactError {
        #[error("missing or unreadable element: {0}")]
        Missing(&'static str),
        #[error("pixel data is encapsulated (compressed); transcoding is not supported")]
        Encapsulated,
        #[error("unsupported pixel format: BitsAllocated={0}")]
        UnsupportedBits(u16),
    }

    fn int(obj: &FileDicomObject<InMemDicomObject>, tag: dicom_core::Tag) -> Option<i64> {
        obj.element(tag)
            .ok()
            .and_then(|e| e.value().to_int::<i64>().ok())
    }

    /// Black out the given regions (in native pixel coordinates) in the DICOM's pixel
    /// data, for uncompressed transfer syntaxes. Endianness is handled by dicom-rs on
    /// write. Compressed pixel data is rejected (fail-closed).
    pub fn redact_dicom_pixels(
        obj: &mut FileDicomObject<InMemDicomObject>,
        boxes: &[TextBox],
    ) -> Result<(), RedactError> {
        if boxes.is_empty() {
            return Ok(());
        }
        let rows = int(obj, tags::ROWS).ok_or(RedactError::Missing("Rows"))? as usize;
        let cols = int(obj, tags::COLUMNS).ok_or(RedactError::Missing("Columns"))? as usize;
        let samples = int(obj, tags::SAMPLES_PER_PIXEL).unwrap_or(1) as usize;
        let bits_alloc = int(obj, tags::BITS_ALLOCATED).unwrap_or(0) as u16;
        let bits_stored = int(obj, tags::BITS_STORED).unwrap_or(bits_alloc as i64) as u32;
        let signed = int(obj, tags::PIXEL_REPRESENTATION).unwrap_or(0) == 1;
        let frames = int(obj, tags::NUMBER_OF_FRAMES).unwrap_or(1).max(1) as usize;
        let planar = int(obj, tags::PLANAR_CONFIGURATION).unwrap_or(0) == 1;
        let monochrome1 = obj
            .element(tags::PHOTOMETRIC_INTERPRETATION)
            .ok()
            .and_then(|e| e.value().to_str().ok())
            .map(|s| s.trim().eq_ignore_ascii_case("MONOCHROME1"))
            .unwrap_or(false);

        let pixel_el = obj
            .element(tags::PIXEL_DATA)
            .map_err(|_| RedactError::Missing("PixelData"))?;
        let vr = pixel_el.header().vr();
        if !matches!(pixel_el.value(), Value::Primitive(_)) {
            return Err(RedactError::Encapsulated);
        }

        // "black" stored value: lowest displayed value for MONOCHROME2 / RGB, highest for
        // the inverted MONOCHROME1.
        let frame_len = rows * cols * samples;
        let regions = clamp_regions(boxes, rows, cols);

        match bits_alloc {
            16 => {
                let mut data: Vec<u16> = pixel_el
                    .value()
                    .to_multi_int::<u16>()
                    .map_err(|_| RedactError::Missing("PixelData(u16)"))?;
                let black = black_value(bits_stored, signed, monochrome1) as u16;
                paint(
                    &mut data, black, frame_len, cols, samples, planar, rows, frames, &regions,
                );
                obj.put(DataElement::new(
                    tags::PIXEL_DATA,
                    vr,
                    PrimitiveValue::U16(data.into()),
                ));
            }
            8 => {
                let mut data: Vec<u8> = pixel_el
                    .value()
                    .to_multi_int::<u8>()
                    .map_err(|_| RedactError::Missing("PixelData(u8)"))?;
                let black = black_value(bits_stored, signed, monochrome1) as u8;
                paint(
                    &mut data, black, frame_len, cols, samples, planar, rows, frames, &regions,
                );
                obj.put(DataElement::new(
                    tags::PIXEL_DATA,
                    vr,
                    PrimitiveValue::U8(data.into()),
                ));
            }
            other => return Err(RedactError::UnsupportedBits(other)),
        }
        Ok(())
    }

    fn black_value(bits_stored: u32, signed: bool, monochrome1: bool) -> i64 {
        let bits = bits_stored.clamp(1, 32);
        if monochrome1 {
            // inverted: white is low, black is the maximum value
            if signed {
                (1i64 << (bits - 1)) - 1
            } else {
                (1i64 << bits) - 1
            }
        } else if signed {
            -(1i64 << (bits - 1))
        } else {
            0
        }
    }

    fn clamp_regions(
        boxes: &[TextBox],
        rows: usize,
        cols: usize,
    ) -> Vec<(usize, usize, usize, usize)> {
        boxes
            .iter()
            .map(|b| {
                let (x0, y0, x1, y1) = b.aabb(cols as u32, rows as u32);
                (
                    x0 as usize,
                    y0 as usize,
                    (x1 as usize).min(cols),
                    (y1 as usize).min(rows),
                )
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn paint<T: Copy>(
        data: &mut [T],
        black: T,
        frame_len: usize,
        cols: usize,
        samples: usize,
        planar: bool,
        rows: usize,
        frames: usize,
        regions: &[(usize, usize, usize, usize)],
    ) {
        for f in 0..frames {
            let base = f * frame_len;
            if base >= data.len() {
                break;
            }
            for &(x0, y0, x1, y1) in regions {
                for y in y0..y1 {
                    for x in x0..x1 {
                        for c in 0..samples {
                            let idx = if planar {
                                base + c * rows * cols + y * cols + x
                            } else {
                                base + (y * cols + x) * samples + c
                            };
                            if idx < data.len() {
                                data[idx] = black;
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn redact_image_blacks_out_box() {
        let mut img = DynamicImage::ImageRgb8(RgbImage::from_pixel(20, 20, Rgb([200, 200, 200])));
        let b = TextBox {
            points: [(4.0, 4.0), (10.0, 4.0), (10.0, 8.0), (4.0, 8.0)],
            confidence: 1.0,
        };
        redact_image(&mut img, &[b]);
        assert_eq!(img.get_pixel(5, 5), Rgba([0, 0, 0, 255])); // inside box
        assert_eq!(img.get_pixel(15, 15), Rgba([200, 200, 200, 255])); // outside
    }
}
