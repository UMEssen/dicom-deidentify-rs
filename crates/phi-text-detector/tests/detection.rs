//! Real ONNX detection on committed fixtures. Requires the model
//! (`models/ppocr_det.onnx`, fetched via `scripts/fetch-model.sh`); skips if absent.

use phi_text_detector::{DetectorConfig, OnnxTextDetector, TextDetector};
use std::path::PathBuf;

fn model_path() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/models/ppocr_det.onnx"
    ))
}

fn fixture(name: &str) -> image::DynamicImage {
    let p = format!("{}/tests/data/{}", env!("CARGO_MANIFEST_DIR"), name);
    image::open(&p).unwrap_or_else(|e| panic!("open {p}: {e}"))
}

/// Load the detector, or `None` (with a notice) if the model isn't present.
fn detector() -> Option<OnnxTextDetector> {
    let path = model_path();
    if !path.exists() {
        eprintln!(
            "skipping detection test: model not found at {} (run scripts/fetch-model.sh)",
            path.display()
        );
        return None;
    }
    Some(
        OnnxTextDetector::new(DetectorConfig {
            model_path: path,
            ..Default::default()
        })
        .expect("load detector"),
    )
}

#[test]
fn detects_text_in_positive_fixture() {
    let Some(det) = detector() else { return };
    let result = det.detect(&fixture("positive_text.png")).unwrap();
    assert!(result.has_text, "expected text to be detected");
    assert!(
        !result.boxes.is_empty(),
        "expected at least one text box, got none"
    );
    assert!(result.boxes.iter().all(|b| b.confidence > 0.0));
}

#[test]
fn no_text_in_negative_fixture() {
    let Some(det) = detector() else { return };
    let result = det.detect(&fixture("negative_no_text.png")).unwrap();
    assert!(
        !result.has_text,
        "did not expect text in a blank gradient, got {:?}",
        result.boxes
    );
}
