//! Burned-in text / PHI screening for DICOM images.
//!
//! Renders a DICOM image (or takes a plain image), runs a PaddleOCR DB text *detector*
//! via ONNX Runtime, post-processes the probability map into text boxes, and combines
//! that with DICOM metadata into a screening decision. Detection-only (no OCR) is
//! sufficient for flagging possible PHI.

pub mod db_postprocess;
pub mod image_prefilter;
pub mod onnx_detector;
pub mod screening;
pub mod types;

#[cfg(feature = "dicom")]
pub mod dicom_render;

pub use onnx_detector::OnnxTextDetector;
pub use screening::{decide, MetadataFlags, PhiScreeningDecision, ScreeningConfig};
pub use types::{DetectionResult, DetectorConfig, TextBox, TextDetector};
