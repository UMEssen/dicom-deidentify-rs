//! Cheap pre-detection helpers: margin crops and a contrast gate.
//!
//! Most burned-in PHI sits in the image margins, not the central anatomy. Running the
//! detector on margin crops first is cheaper; the contrast gate skips near-uniform
//! regions that cannot contain text.

use image::{DynamicImage, GenericImageView};

/// A named crop region of an image.
pub struct MarginRegion {
    pub name: &'static str,
    pub image: DynamicImage,
}

/// Crop the four margins, each spanning `fraction` (0..1) of the corresponding dimension.
pub fn margin_crops(image: &DynamicImage, fraction: f32) -> Vec<MarginRegion> {
    let (w, h) = image.dimensions();
    let mh = (((h as f32) * fraction).round() as u32).clamp(1, h);
    let mw = (((w as f32) * fraction).round() as u32).clamp(1, w);
    vec![
        MarginRegion {
            name: "top",
            image: image.crop_imm(0, 0, w, mh),
        },
        MarginRegion {
            name: "bottom",
            image: image.crop_imm(0, h - mh, w, mh),
        },
        MarginRegion {
            name: "left",
            image: image.crop_imm(0, 0, mw, h),
        },
        MarginRegion {
            name: "right",
            image: image.crop_imm(w - mw, 0, mw, h),
        },
    ]
}

/// Cheap gate: returns false for near-uniform images (std-dev of luminance below
/// `min_stddev`), which cannot plausibly contain text — skip the detector on those.
pub fn likely_has_marks(image: &DynamicImage, min_stddev: f32) -> bool {
    let gray = image.to_luma8();
    let raw = gray.as_raw();
    let n = raw.len() as f64;
    if n == 0.0 {
        return false;
    }
    let (mut sum, mut sumsq) = (0f64, 0f64);
    for &p in raw {
        let v = p as f64;
        sum += v;
        sumsq += v * v;
    }
    let mean = sum / n;
    let var = (sumsq / n - mean * mean).max(0.0);
    (var.sqrt() as f32) >= min_stddev
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn uniform_image_is_gated_out() {
        let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(40, 40, Rgb([128, 128, 128])));
        assert!(!likely_has_marks(&img, 5.0));
    }

    #[test]
    fn high_contrast_image_passes_gate() {
        let mut img = RgbImage::from_pixel(40, 40, Rgb([0, 0, 0]));
        for x in 0..40 {
            for y in 0..20 {
                img.put_pixel(x, y, Rgb([255, 255, 255]));
            }
        }
        assert!(likely_has_marks(&DynamicImage::ImageRgb8(img), 5.0));
    }

    #[test]
    fn margin_crops_cover_expected_sizes() {
        let img = DynamicImage::ImageRgb8(RgbImage::new(100, 200));
        let crops = margin_crops(&img, 0.15);
        assert_eq!(crops.len(), 4);
        assert_eq!(crops[0].image.dimensions(), (100, 30)); // top: full width, 15% height
        assert_eq!(crops[2].image.dimensions(), (15, 200)); // left: 15% width, full height
    }
}
