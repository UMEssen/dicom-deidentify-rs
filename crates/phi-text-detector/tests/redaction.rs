//! End-to-end: detect -> OCR -> sensitivity filter -> redact burned-in PHI in a real
//! DICOM, then confirm the text is gone. Requires the detector + recognizer models
//! (fetched via scripts/fetch-model.sh); skips if absent.

use phi_text_detector::{
    dicom_render, DetectorConfig, OnnxTextDetector, RedactionPipeline, TextDetector,
};
use std::path::{Path, PathBuf};

fn model(name: &str) -> PathBuf {
    PathBuf::from(format!("{}/models/{}", env!("CARGO_MANIFEST_DIR"), name))
}
fn fixture() -> String {
    format!("{}/tests/data/ct_with_text.dcm", env!("CARGO_MANIFEST_DIR"))
}

fn models_present() -> bool {
    ["ppocr_det.onnx", "ppocr_rec.onnx", "ppocr_keys_v1.txt"]
        .iter()
        .all(|m| Path::new(&model(m)).exists())
}

#[test]
fn redacts_burned_in_phi_and_text_disappears() {
    if !models_present() {
        eprintln!("skipping: detector/recognizer models not present");
        return;
    }
    let pipeline = RedactionPipeline::new(
        &model("ppocr_det.onnx"),
        &model("ppocr_rec.onnx"),
        &model("ppocr_keys_v1.txt"),
    )
    .unwrap();

    let mut obj = dicom_object::open_file(fixture()).unwrap();

    // sanity: the detector sees burned-in text before redaction
    let before = {
        let img = dicom_render::render_first_frame(&obj).unwrap();
        OnnxTextDetector::new(DetectorConfig {
            model_path: model("ppocr_det.onnx"),
            ..Default::default()
        })
        .unwrap()
        .detect(&img)
        .unwrap()
    };
    assert!(
        before.has_text,
        "fixture should contain detectable burned-in text"
    );

    // run the redaction pipeline (only sensitive regions)
    let report = pipeline.redact_dicom(&mut obj, false).unwrap();
    assert!(
        report.redacted >= 1,
        "expected sensitive PHI to be redacted; outcomes: {:?}",
        report.regions
    );
    assert!(
        report.regions.iter().any(|r| r.sensitive),
        "expected at least one region flagged sensitive (OCR: {:?})",
        report.regions.iter().map(|r| &r.text).collect::<Vec<_>>()
    );

    // after redaction, re-render and re-detect: the burned-in text is gone
    let after = {
        let img = dicom_render::render_first_frame(&obj).unwrap();
        OnnxTextDetector::new(DetectorConfig {
            model_path: model("ppocr_det.onnx"),
            ..Default::default()
        })
        .unwrap()
        .detect(&img)
        .unwrap()
    };
    assert!(
        after.boxes.len() < before.boxes.len(),
        "redaction should reduce detected text regions ({} -> {})",
        before.boxes.len(),
        after.boxes.len()
    );
}

#[test]
fn redact_all_blacks_out_every_region() {
    if !models_present() {
        return;
    }
    let pipeline = RedactionPipeline::new(
        &model("ppocr_det.onnx"),
        &model("ppocr_rec.onnx"),
        &model("ppocr_keys_v1.txt"),
    )
    .unwrap();
    let mut obj = dicom_object::open_file(fixture()).unwrap();
    let report = pipeline.redact_dicom(&mut obj, true).unwrap();
    // with redact_all, every detected region is redacted
    assert_eq!(report.redacted, report.regions.len());
    assert!(report.redacted >= 1);
}
