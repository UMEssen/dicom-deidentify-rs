//! `phi-screen` — screen images or DICOM files for burned-in text / PHI.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Parser;
use phi_text_detector::{
    decide, DetectionResult, DetectorConfig, MetadataFlags, OnnxTextDetector, PhiScreeningDecision,
    ScreeningConfig, TextBox, TextDetector,
};

/// Detect burned-in text in images or DICOM files (a PHI screening aid).
#[derive(Parser, Debug)]
#[command(name = "phi-screen", version, about)]
struct Cli {
    /// Image (.png/.jpg/...), DICOM (.dcm) file, or a directory to scan recursively.
    input: PathBuf,

    /// Path to the PaddleOCR DB detector ONNX model.
    #[arg(long, default_value = "models/ppocr_det.onnx")]
    model: PathBuf,

    /// Write one JSON object per file (JSONL) to this path. Default: pretty JSON to stdout.
    #[arg(long)]
    jsonl: Option<PathBuf>,

    /// Override the detection box-confidence threshold (higher = fewer detections).
    #[arg(long)]
    box_threshold: Option<f32>,
}

#[derive(serde::Serialize)]
struct Report {
    path: String,
    has_text: bool,
    decision: PhiScreeningDecision,
    boxes: Vec<TextBox>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    let mut config = DetectorConfig {
        model_path: cli.model.clone(),
        ..Default::default()
    };
    if let Some(t) = cli.box_threshold {
        config.box_threshold = t;
    }
    let detector = OnnxTextDetector::new(config)
        .with_context(|| format!("initializing detector from {}", cli.model.display()))?;
    let screening = ScreeningConfig::default();

    let files = collect_inputs(&cli.input)?;
    let reports: Vec<Report> = files
        .iter()
        .map(|p| screen_one(p, &detector, &screening))
        .collect();

    match &cli.jsonl {
        Some(path) => {
            let mut out = String::new();
            for r in &reports {
                out.push_str(&serde_json::to_string(r)?);
                out.push('\n');
            }
            std::fs::write(path, out).with_context(|| format!("writing {}", path.display()))?;
        }
        None => println!("{}", serde_json::to_string_pretty(&reports)?),
    }

    // exit non-zero if anything is not Safe, so the tool is scriptable as a gate
    if reports
        .iter()
        .any(|r| r.decision != PhiScreeningDecision::Safe)
    {
        std::process::exit(2);
    }
    Ok(())
}

fn screen_one(path: &Path, detector: &OnnxTextDetector, screening: &ScreeningConfig) -> Report {
    match screen_inner(path, detector, screening) {
        Ok((detection, decision)) => Report {
            path: path.display().to_string(),
            has_text: detection.has_text,
            decision,
            boxes: detection.boxes,
            error: None,
        },
        // fail-closed: if we cannot screen a file, flag it for review
        Err(e) => Report {
            path: path.display().to_string(),
            has_text: false,
            decision: PhiScreeningDecision::Review,
            boxes: Vec::new(),
            error: Some(e.to_string()),
        },
    }
}

fn screen_inner(
    path: &Path,
    detector: &OnnxTextDetector,
    screening: &ScreeningConfig,
) -> Result<(DetectionResult, PhiScreeningDecision)> {
    if is_dicom(path) {
        screen_dicom(path, detector, screening)
    } else {
        let image =
            image::open(path).with_context(|| format!("opening image {}", path.display()))?;
        let detection = detector.detect(&image)?;
        let decision = decide(screening, &MetadataFlags::default(), Some(&detection));
        Ok((detection, decision))
    }
}

#[cfg(feature = "dicom")]
fn screen_dicom(
    path: &Path,
    detector: &OnnxTextDetector,
    screening: &ScreeningConfig,
) -> Result<(DetectionResult, PhiScreeningDecision)> {
    use phi_text_detector::dicom_render;
    let obj = dicom_render::open(path)?;
    let meta = dicom_render::metadata_flags(&obj);
    let image = dicom_render::render_first_frame(&obj)?;
    let detection = detector.detect(&image)?;
    let decision = decide(screening, &meta, Some(&detection));
    Ok((detection, decision))
}

#[cfg(not(feature = "dicom"))]
fn screen_dicom(
    _path: &Path,
    _detector: &OnnxTextDetector,
    _screening: &ScreeningConfig,
) -> Result<(DetectionResult, PhiScreeningDecision)> {
    anyhow::bail!("DICOM input requires the `dicom` feature")
}

fn is_dicom(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some(e) if e.eq_ignore_ascii_case("dcm") || e.eq_ignore_ascii_case("dicom")
    )
}

/// Collect a single file, or all image/DICOM files under a directory (recursively).
fn collect_inputs(input: &Path) -> Result<Vec<PathBuf>> {
    if input.is_file() {
        return Ok(vec![input.to_path_buf()]);
    }
    if !input.is_dir() {
        anyhow::bail!("input {} does not exist", input.display());
    }
    let mut out = Vec::new();
    let mut stack = vec![input.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let p = entry?.path();
            if p.is_dir() {
                stack.push(p);
            } else if is_screenable(&p) {
                out.push(p);
            }
        }
    }
    out.sort();
    Ok(out)
}

fn is_screenable(path: &Path) -> bool {
    is_dicom(path)
        || matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .as_deref(),
            Some("png" | "jpg" | "jpeg" | "bmp" | "tif" | "tiff")
        )
}
