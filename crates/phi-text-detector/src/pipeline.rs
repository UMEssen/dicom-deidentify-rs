//! End-to-end redaction pipeline: detect text -> recognize it -> check sensitivity ->
//! black out flagged regions in the DICOM pixel data.

use crate::dicom_render;
use crate::ocr_recognizer::OnnxTextRecognizer;
use crate::onnx_detector::OnnxTextDetector;
use crate::redact::redact_dicom_pixels;
use crate::sensitivity::{RuleBasedFilter, SensitivityFilter};
use crate::types::{DetectorConfig, TextBox, TextDetector};
use anyhow::Result;
use dicom_object::{FileDicomObject, InMemDicomObject};
use std::path::Path;

/// What happened to one detected region.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RegionOutcome {
    pub text: String,
    pub sensitive: bool,
    pub categories: Vec<String>,
    pub redacted: bool,
    pub bbox: TextBox,
}

/// Summary of a redaction run.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RedactionReport {
    pub regions: Vec<RegionOutcome>,
    pub redacted: usize,
}

/// Detector + recognizer + sensitivity filter wired together for DICOM redaction.
pub struct RedactionPipeline {
    detector: OnnxTextDetector,
    recognizer: OnnxTextRecognizer,
    filter: Box<dyn SensitivityFilter + Send + Sync>,
}

impl RedactionPipeline {
    /// Build a pipeline from the detector model, recognizer model, and character dictionary,
    /// using the default rule-based (local, offline) sensitivity filter.
    pub fn new(det_model: &Path, rec_model: &Path, dict: &Path) -> Result<Self> {
        let detector = OnnxTextDetector::new(DetectorConfig {
            model_path: det_model.to_path_buf(),
            ..Default::default()
        })?;
        let recognizer = OnnxTextRecognizer::new(rec_model, dict)?;
        Ok(Self {
            detector,
            recognizer,
            filter: Box::new(RuleBasedFilter::new()),
        })
    }

    /// Use a custom sensitivity filter instead of the default rule-based one.
    pub fn with_filter(mut self, filter: Box<dyn SensitivityFilter + Send + Sync>) -> Self {
        self.filter = filter;
        self
    }

    /// Detect, recognize and (where sensitive, or all when `redact_all`) black out text in
    /// the first frame's pixel data, in place.
    pub fn redact_dicom(
        &self,
        obj: &mut FileDicomObject<InMemDicomObject>,
        redact_all: bool,
    ) -> Result<RedactionReport> {
        let native = dicom_render::render_first_frame(obj)?;

        // Detection and OCR need enough resolution: upscale small images to a working
        // resolution so detected text crops are legible, then map boxes back to native
        // pixel coordinates for the redaction write-back.
        let max_side = native.width().max(native.height()).max(1) as f32;
        let scale = (1024.0 / max_side).clamp(1.0, 8.0);
        let work = if scale > 1.0 {
            native.resize_exact(
                (native.width() as f32 * scale).round() as u32,
                (native.height() as f32 * scale).round() as u32,
                image::imageops::FilterType::Lanczos3,
            )
        } else {
            native.clone()
        };
        let sx = native.width() as f32 / work.width() as f32;
        let sy = native.height() as f32 / work.height() as f32;

        let detection = self.detector.detect(&work)?;
        let mut regions = Vec::with_capacity(detection.boxes.len());
        let mut to_redact = Vec::new();
        for b in &detection.boxes {
            let recognition = self.recognizer.recognize(&work, b)?;
            let verdict = self.filter.is_sensitive(&recognition.text);
            let redacted = redact_all || verdict.sensitive;
            // box in native pixel coordinates (for the DICOM write-back / report)
            let native_box = TextBox {
                points: b.points.map(|(x, y)| (x * sx, y * sy)),
                confidence: b.confidence,
            };
            if redacted {
                to_redact.push(native_box.clone());
            }
            regions.push(RegionOutcome {
                text: recognition.text,
                sensitive: verdict.sensitive,
                categories: verdict.categories,
                redacted,
                bbox: native_box,
            });
        }

        redact_dicom_pixels(obj, &to_redact)?;
        Ok(RedactionReport {
            redacted: to_redact.len(),
            regions,
        })
    }
}
