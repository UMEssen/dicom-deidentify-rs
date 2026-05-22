//! Command-line interface for `dicom-deidentify`.
//!
//! De-identifies DICOM files on disk, or streams them through stdin/stdout so bytes from
//! tools like `curl` can be piped directly through the de-identifier.

use std::collections::HashMap;
use std::error::Error;
use std::io::{self, Cursor, Read, Write};

use clap::{Parser, ValueEnum};
use dicom_core::dictionary::{DataDictionary, DataDictionaryEntry};
use dicom_core::Tag;
use dicom_deidentify::{Deidentify, ProfileOption};
use dicom_dictionary_std::StandardDataDictionary;
use dicom_object::file::{OpenFileOptions, ReadPreamble};
use dicom_object::open_file;

/// De-identify DICOM files per DICOM PS3.15 / Supplement 142.
///
/// Reads from a file or stdin (`-`) and writes to a file or stdout (`-`), so it can be
/// used both on local files and as a filter in a pipeline, e.g.:
///
///   curl -s https://host/study/instance.dcm | dicom-deidentify - - > clean.dcm
#[derive(Parser, Debug)]
#[command(name = "dicom-deidentify", version, about, long_about = None)]
struct Cli {
    /// Input DICOM file, or `-` to read from stdin.
    #[arg(default_value = "-")]
    input: String,

    /// Output DICOM file, or `-` to write to stdout.
    #[arg(default_value = "-")]
    output: String,

    /// Overwrite the input file in place (requires a file input, not stdin).
    #[arg(short = 'i', long, conflicts_with = "output")]
    in_place: bool,

    /// Keep a tag unchanged. Accepts a keyword (`PatientSex`) or a tag (`(0010,0040)` /
    /// `0010,0040` / `00100040`). Repeatable.
    #[arg(short = 'k', long = "keep", value_name = "TAG")]
    keep: Vec<String>,

    /// Enable a Supplement 142 retain/clean profile option (on top of the basic profile).
    /// Repeatable.
    #[arg(short = 'r', long = "retain", value_name = "OPTION")]
    retain: Vec<RetainOpt>,

    /// Default replacement value used for removed string attributes.
    #[arg(long, default_value = "removed")]
    dummy: String,

    /// Burned-in text / PHI screening of the pixel data. Tag-based de-identification does
    /// not touch pixels, so `warn` flags images that may still carry PHI and `skip`
    /// suppresses their output entirely.
    #[cfg(feature = "text-detection")]
    #[arg(long, value_enum, default_value_t = DetectTextMode::Off)]
    detect_text: DetectTextMode,

    /// Path to the PaddleOCR DB detector ONNX model (used when --detect-text is set).
    #[cfg(feature = "text-detection")]
    #[arg(long, default_value = "models/ppocr_det.onnx")]
    detector_model: std::path::PathBuf,

    /// Path to the PaddleOCR recognizer ONNX model (used by --detect-text redact).
    #[cfg(feature = "text-detection")]
    #[arg(long, default_value = "models/ppocr_rec.onnx")]
    recognizer_model: std::path::PathBuf,

    /// Path to the recognizer character dictionary (used by --detect-text redact).
    #[cfg(feature = "text-detection")]
    #[arg(long, default_value = "models/ppocr_keys_v1.txt")]
    ocr_dict: std::path::PathBuf,

    /// With --detect-text redact, black out every detected text region instead of only
    /// those whose recognized text is classified sensitive.
    #[cfg(feature = "text-detection")]
    #[arg(long)]
    redact_all_text: bool,
}

/// What to do when burned-in text is detected in the pixel data.
#[cfg(feature = "text-detection")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
enum DetectTextMode {
    /// Do not run text detection.
    Off,
    /// Detect and warn on stderr, but still write the de-identified output.
    Warn,
    /// Detect and, if text is found, write no output for that image (exit code 3).
    Skip,
    /// Detect, OCR, and black out text regions whose content is classified sensitive
    /// (or all regions with --redact-all-text), then write the redacted output.
    Redact,
}

/// The selectable profile options (the basic profile is always applied as the baseline).
#[derive(Clone, Copy, Debug, ValueEnum)]
enum RetainOpt {
    SafePrivate,
    Uids,
    DeviceIdent,
    InstIdent,
    PatientChars,
    LongFullDates,
    LongModifDates,
    CleanDesc,
    CleanStructCont,
    CleanGraph,
}

impl RetainOpt {
    fn to_profile(self) -> ProfileOption {
        match self {
            RetainOpt::SafePrivate => ProfileOption::RetainSafePrivate,
            RetainOpt::Uids => ProfileOption::RetainUids,
            RetainOpt::DeviceIdent => ProfileOption::RetainDeviceIdent,
            RetainOpt::InstIdent => ProfileOption::RetainInstIdent,
            RetainOpt::PatientChars => ProfileOption::RetainPatientChars,
            RetainOpt::LongFullDates => ProfileOption::RetainLongFullDates,
            RetainOpt::LongModifDates => ProfileOption::RetainLongModifDates,
            RetainOpt::CleanDesc => ProfileOption::CleanDesc,
            RetainOpt::CleanStructCont => ProfileOption::CleanStructCont,
            RetainOpt::CleanGraph => ProfileOption::CleanGraph,
        }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("dicom-deidentify: error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();

    if cli.in_place && cli.input == "-" {
        return Err("--in-place requires a file input, not stdin".into());
    }

    // --- read ---
    let mut obj = if cli.input == "-" {
        // A piped file (e.g. from curl) is a complete DICOM file including the 128-byte
        // preamble. Buffer stdin so we can seek, and let Auto detect the preamble.
        let mut bytes = Vec::new();
        io::stdin().lock().read_to_end(&mut bytes)?;
        OpenFileOptions::new()
            .read_preamble(ReadPreamble::Auto)
            .from_reader(Cursor::new(bytes))?
    } else {
        open_file(&cli.input)?
    };

    // --- optional burned-in text handling (on the pixels) ---
    // Runs before de-identification: de-identification never alters pixel data, and
    // screening wants to read BurnedInAnnotation before it is scrubbed.
    #[cfg(feature = "text-detection")]
    let label = if cli.input == "-" {
        "<stdin>".to_string()
    } else {
        cli.input.clone()
    };
    #[cfg(feature = "text-detection")]
    let mut text_flag: Option<(bool, String)> = None;
    #[cfg(feature = "text-detection")]
    match cli.detect_text {
        DetectTextMode::Off => {}
        DetectTextMode::Warn | DetectTextMode::Skip => {
            text_flag = Some(screen_pixels(&obj, &cli.detector_model)?);
        }
        DetectTextMode::Redact => {
            let n = redact_pixels(
                &mut obj,
                &cli.detector_model,
                &cli.recognizer_model,
                &cli.ocr_dict,
                cli.redact_all_text,
            )?;
            eprintln!("dicom-deidentify: redacted {n} text region(s) in {label}");
        }
    }

    // --- configure ---
    let mut options = vec![ProfileOption::Basic];
    options.extend(cli.retain.iter().map(|r| r.to_profile()));

    let keep: Vec<Tag> = cli
        .keep
        .iter()
        .map(|s| parse_tag(s))
        .collect::<Result<_, _>>()?;

    let mut deid = Deidentify::new()
        .with_options(options)
        .keep(keep)
        .with_dummies(cli.dummy, HashMap::new());

    // --- de-identify (dataset + file-meta) ---
    deid.deidentify_file(&mut obj)?;

    // --- apply the text-detection policy ---
    #[cfg(feature = "text-detection")]
    if let Some((flagged, summary)) = &text_flag {
        if *flagged {
            match cli.detect_text {
                DetectTextMode::Warn => {
                    eprintln!(
                        "dicom-deidentify: WARNING: possible burned-in text in {label} [{summary}] — output still written"
                    );
                }
                DetectTextMode::Skip => {
                    eprintln!(
                        "dicom-deidentify: SKIPPED {label}: possible burned-in text [{summary}] — no output written"
                    );
                    std::process::exit(3);
                }
                DetectTextMode::Off | DetectTextMode::Redact => {}
            }
        }
    }

    // --- write ---
    let out = if cli.in_place {
        cli.input.as_str()
    } else {
        cli.output.as_str()
    };
    if out == "-" {
        let stdout = io::stdout();
        let mut lock = stdout.lock();
        obj.write_all(&mut lock)?;
        lock.flush()?;
    } else {
        obj.write_to_file(out)?;
    }
    Ok(())
}

/// Screen the rendered pixels for burned-in text. Returns `(flagged, summary)` where
/// `flagged` is true when the screening decision is anything other than `Safe`.
#[cfg(feature = "text-detection")]
fn screen_pixels(
    obj: &dicom_object::FileDicomObject<dicom_object::InMemDicomObject>,
    model: &std::path::Path,
) -> Result<(bool, String), Box<dyn Error>> {
    use phi_text_detector::{
        decide, dicom_render, DetectorConfig, OnnxTextDetector, PhiScreeningDecision,
        ScreeningConfig, TextDetector,
    };
    // phi-text-detector reports errors as anyhow::Error (not std::error::Error); funnel
    // them through their Display string so we needn't depend on anyhow here.
    let detector = OnnxTextDetector::new(DetectorConfig {
        model_path: model.to_path_buf(),
        ..Default::default()
    })
    .map_err(|e| -> Box<dyn Error> { e.to_string().into() })?;
    let meta = dicom_render::metadata_flags(obj);
    let image = dicom_render::render_first_frame(obj)
        .map_err(|e| -> Box<dyn Error> { e.to_string().into() })?;
    let detection = detector
        .detect(&image)
        .map_err(|e| -> Box<dyn Error> { e.to_string().into() })?;
    let decision = decide(&ScreeningConfig::default(), &meta, Some(&detection));
    let summary = format!("{:?}, {} box(es)", decision, detection.boxes.len());
    Ok((decision != PhiScreeningDecision::Safe, summary))
}

/// Detect, OCR and black out sensitive (or all) text regions in the pixel data.
/// Returns the number of redacted regions.
#[cfg(feature = "text-detection")]
fn redact_pixels(
    obj: &mut dicom_object::FileDicomObject<dicom_object::InMemDicomObject>,
    detector_model: &std::path::Path,
    recognizer_model: &std::path::Path,
    dict: &std::path::Path,
    redact_all: bool,
) -> Result<usize, Box<dyn Error>> {
    use phi_text_detector::RedactionPipeline;
    let pipeline = RedactionPipeline::new(detector_model, recognizer_model, dict)
        .map_err(|e| -> Box<dyn Error> { e.to_string().into() })?;
    let report = pipeline
        .redact_dicom(obj, redact_all)
        .map_err(|e| -> Box<dyn Error> { e.to_string().into() })?;
    Ok(report.redacted)
}

/// Parse a tag from a DICOM keyword (`PatientName`) or a hex form: `(gggg,eeee)`,
/// `gggg,eeee`, or `ggggeeee`.
fn parse_tag(s: &str) -> Result<Tag, String> {
    let s = s.trim();
    if let Some(entry) = StandardDataDictionary.by_name(s) {
        return Ok(entry.tag());
    }
    // strip parentheses/whitespace, keep hex digits and the separating comma
    let cleaned: String = s
        .chars()
        .filter(|c| c.is_ascii_hexdigit() || *c == ',')
        .collect();
    let (group, element) = match cleaned.split_once(',') {
        Some((g, e)) => (g, e),
        None if cleaned.len() == 8 => cleaned.split_at(4),
        _ => {
            return Err(format!(
                "unrecognized tag '{s}' (use a keyword or (gggg,eeee))"
            ))
        }
    };
    let group =
        u16::from_str_radix(group, 16).map_err(|_| format!("invalid tag group in '{s}'"))?;
    let element =
        u16::from_str_radix(element, 16).map_err(|_| format!("invalid tag element in '{s}'"))?;
    Ok(Tag(group, element))
}
