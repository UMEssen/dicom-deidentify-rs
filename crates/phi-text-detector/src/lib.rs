//! Burned-in text / PHI screening for DICOM images.
//!
//! Renders a DICOM image (or takes a plain image), runs a PaddleOCR DB text *detector*
//! via ONNX Runtime, post-processes the probability map into text boxes, and combines
//! that with DICOM metadata into a screening decision. Detection-only (no OCR) is
//! sufficient for flagging possible PHI.

pub mod db_postprocess;
pub mod image_prefilter;
pub mod ocr_recognizer;
pub mod onnx_detector;
pub mod redact;
pub mod screening;
pub mod sensitivity;
pub mod types;

#[cfg(feature = "dicom")]
pub mod dicom_render;
#[cfg(feature = "dicom")]
pub mod pipeline;

pub use ocr_recognizer::{OnnxTextRecognizer, Recognition};
pub use onnx_detector::OnnxTextDetector;
pub use redact::redact_image;
pub use screening::{decide, MetadataFlags, PhiScreeningDecision, ScreeningConfig};
pub use sensitivity::{RuleBasedFilter, SensitivityFilter, SensitivityVerdict};
pub use types::{DetectionResult, DetectorConfig, TextBox, TextDetector};

#[cfg(feature = "dicom")]
pub use pipeline::{RedactionPipeline, RedactionReport, RegionOutcome};
#[cfg(feature = "dicom")]
pub use redact::{redact_dicom_pixels, RedactError};
