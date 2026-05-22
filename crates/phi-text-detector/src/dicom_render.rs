//! DICOM pixel rendering and metadata extraction (requires the `dicom` feature).
//!
//! Kept behind a thin interface so the rendering backend (dicom-rs here) can be swapped
//! for DCMTK bindings or an existing rendering path later.

use crate::screening::MetadataFlags;
use anyhow::{anyhow, Result};
use dicom_dictionary_std::tags;
use dicom_object::{FileDicomObject, InMemDicomObject};
use dicom_pixeldata::PixelDecoder;
use image::DynamicImage;
use std::path::Path;

/// Secondary Capture Image Storage SOP class UID prefix.
const SECONDARY_CAPTURE_PREFIX: &str = "1.2.840.10008.5.1.4.1.1.7";

/// Open a DICOM file.
pub fn open(path: &Path) -> Result<FileDicomObject<InMemDicomObject>> {
    dicom_object::open_file(path).map_err(|e| anyhow!("open {}: {e}", path.display()))
}

/// Render the first frame to an 8-bit image, applying the modality/VOI LUT and windowing.
pub fn render_first_frame(obj: &FileDicomObject<InMemDicomObject>) -> Result<DynamicImage> {
    let decoded = obj
        .decode_pixel_data()
        .map_err(|e| anyhow!("decode pixel data: {e}"))?;
    decoded
        .to_dynamic_image(0)
        .map_err(|e| anyhow!("render frame: {e}"))
}

/// Extract the metadata flags relevant to burned-in-PHI screening.
pub fn metadata_flags(obj: &FileDicomObject<InMemDicomObject>) -> MetadataFlags {
    let s = |tag| {
        obj.element(tag)
            .ok()
            .and_then(|e| e.value().to_str().ok())
            .map(|c| c.trim().trim_end_matches('\0').trim().to_string())
            .filter(|x| !x.is_empty())
    };

    let modality = s(tags::MODALITY);
    let burned_in_annotation = s(tags::BURNED_IN_ANNOTATION).map(|v| v.eq_ignore_ascii_case("YES"));
    let sop_class = s(tags::SOP_CLASS_UID).unwrap_or_default();
    let secondary_capture =
        sop_class.starts_with(SECONDARY_CAPTURE_PREFIX) || modality.as_deref() == Some("SC");

    MetadataFlags {
        burned_in_annotation,
        modality,
        secondary_capture,
    }
}
