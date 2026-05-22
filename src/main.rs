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
