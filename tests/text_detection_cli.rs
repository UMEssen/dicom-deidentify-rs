//! Tests for the optional --detect-text policy in the de-identification CLI.
//! Compiled only with the `text-detection` feature; skips if the ONNX model is absent.
#![cfg(feature = "text-detection")]

use dicom_core::{DataElement, PrimitiveValue, VR};
use dicom_dictionary_std::tags;
use dicom_object::{open_file, InMemDicomObject};
use std::path::PathBuf;
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_dicom-deidentify");
const MODELS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/crates/phi-text-detector/models"
);
const MODEL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/crates/phi-text-detector/models/ppocr_det.onnx"
);
const REC: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/crates/phi-text-detector/models/ppocr_rec.onnx"
);
const DICT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/crates/phi-text-detector/models/ppocr_keys_v1.txt"
);
const CT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/CT_small.dcm");
const CT_WITH_TEXT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/crates/phi-text-detector/tests/data/ct_with_text.dcm"
);

fn model_present() -> bool {
    std::path::Path::new(MODEL).exists()
}

fn ocr_models_present() -> bool {
    [MODEL, REC, DICT]
        .iter()
        .all(|m| std::path::Path::new(m).exists())
}

fn tmp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("phi_{}_{}.dcm", name, std::process::id()))
}

/// Write a copy of CT_small marked with a given BurnedInAnnotation value (so screening
/// flags it without needing burned-in pixels), to a uniquely-named temp path.
fn flagged_input(slot: &str, tag_value: &str) -> PathBuf {
    let mut obj = open_file(CT).unwrap();
    let el: DataElement<InMemDicomObject> = DataElement::new(
        tags::BURNED_IN_ANNOTATION,
        VR::CS,
        PrimitiveValue::from(tag_value),
    );
    obj.put(el);
    let path = tmp(slot);
    obj.write_to_file(&path).unwrap();
    path
}

#[test]
fn skip_mode_suppresses_output_when_flagged() {
    if !model_present() {
        eprintln!("skipping: model absent at {MODEL}");
        return;
    }
    let input = flagged_input("skip_in", "YES");
    let output = tmp("skip_out");
    let _ = std::fs::remove_file(&output);

    let status = Command::new(BIN)
        .args([
            "--detect-text",
            "skip",
            "--detector-model",
            MODEL,
            input.to_str().unwrap(),
            output.to_str().unwrap(),
        ])
        .status()
        .unwrap();

    assert_eq!(
        status.code(),
        Some(3),
        "skip mode should exit 3 when flagged"
    );
    assert!(!output.exists(), "no output should be written in skip mode");
    let _ = std::fs::remove_file(&input);
}

#[test]
fn warn_mode_writes_output_and_warns() {
    if !model_present() {
        return;
    }
    let input = flagged_input("warn_in", "YES");
    let output = tmp("warn_out");
    let _ = std::fs::remove_file(&output);

    let out = Command::new(BIN)
        .args([
            "--detect-text",
            "warn",
            "--detector-model",
            MODEL,
            input.to_str().unwrap(),
            output.to_str().unwrap(),
        ])
        .output()
        .unwrap();

    assert!(out.status.success(), "warn mode should still succeed");
    assert!(output.exists(), "warn mode must still write output");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("WARNING"),
        "warn mode should emit a warning"
    );
    let _ = std::fs::remove_file(&input);
    let _ = std::fs::remove_file(&output);
}

#[test]
fn redact_mode_writes_redacted_output() {
    if !ocr_models_present() {
        eprintln!("skipping: OCR models absent under {MODELS}");
        return;
    }
    let output = tmp("redact_out");
    let _ = std::fs::remove_file(&output);

    let out = Command::new(BIN)
        .args([
            "--detect-text",
            "redact",
            "--detector-model",
            MODEL,
            "--recognizer-model",
            REC,
            "--ocr-dict",
            DICT,
            "--redact-all-text",
            CT_WITH_TEXT,
            output.to_str().unwrap(),
        ])
        .output()
        .unwrap();

    assert!(
        out.status.success(),
        "redact mode failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(output.exists(), "redact mode must write output");
    // it should report having redacted at least one region
    assert!(String::from_utf8_lossy(&out.stderr).contains("redacted"));
    let _ = std::fs::remove_file(&output);
}

#[test]
fn clean_image_is_not_flagged() {
    if !model_present() {
        return;
    }
    // CT_small with BurnedInAnnotation = NO and no burned-in text -> Safe -> written, no warning.
    let input = flagged_input("clean_in", "NO");
    let output = tmp("clean_out");
    let _ = std::fs::remove_file(&output);

    let out = Command::new(BIN)
        .args([
            "--detect-text",
            "skip",
            "--detector-model",
            MODEL,
            input.to_str().unwrap(),
            output.to_str().unwrap(),
        ])
        .output()
        .unwrap();

    assert!(out.status.success(), "clean image should not be skipped");
    assert!(output.exists());
    let _ = std::fs::remove_file(&input);
    let _ = std::fs::remove_file(&output);
}
