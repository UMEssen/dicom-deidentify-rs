//! Tests for the `dicom-deidentify` CLI binary, exercised as a subprocess.

use std::io::{Cursor, Write};
use std::process::{Command, Stdio};

use dicom_dictionary_std::tags;
use dicom_object::file::{OpenFileOptions, ReadPreamble};

const BIN: &str = env!("CARGO_BIN_EXE_dicom-deidentify");
const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/test01.dcm");

fn patient_name(bytes: &[u8]) -> Option<String> {
    let obj = OpenFileOptions::new()
        .read_preamble(ReadPreamble::Auto)
        .from_reader(Cursor::new(bytes.to_vec()))
        .expect("output should be a valid DICOM file");
    field(&obj, tags::PATIENT_NAME)
}

fn field(
    obj: &dicom_object::FileDicomObject<dicom_object::InMemDicomObject>,
    tag: dicom_core::Tag,
) -> Option<String> {
    obj.get(tag)
        .and_then(|e| e.value().to_str().ok())
        .map(|c| c.trim().trim_end_matches('\0').trim().to_string())
}

/// Pipe bytes through the tool (the `curl | dicom-deidentify > out` use case).
#[test]
fn pipes_stdin_to_stdout() {
    let input = std::fs::read(FIXTURE).unwrap();

    let mut child = Command::new(BIN)
        .args(["-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // Feed stdin from a separate thread to avoid a pipe deadlock on large payloads.
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&input).unwrap());
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let name = patient_name(&out.stdout);
    assert!(name.is_some());
    assert_ne!(name.as_deref(), Some("ANDREWS^ROBERT")); // original PHI from the fixture
}

/// File in -> file out, with --keep preserving a tag.
#[test]
fn deidentifies_file_to_file_keeping_a_tag() {
    let original = OpenFileOptions::new()
        .read_preamble(ReadPreamble::Auto)
        .from_reader(Cursor::new(std::fs::read(FIXTURE).unwrap()))
        .unwrap();
    let original_sex = field(&original, tags::PATIENT_SEX);

    let out_path = std::env::temp_dir().join(format!("deid_cli_{}.dcm", std::process::id()));
    let status = Command::new(BIN)
        .args(["--keep", "PatientSex", FIXTURE, out_path.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(status.success());

    let bytes = std::fs::read(&out_path).unwrap();
    assert_ne!(patient_name(&bytes).as_deref(), Some("ANDREWS^ROBERT"));

    // PatientSex was kept unchanged
    let out_obj = OpenFileOptions::new()
        .read_preamble(ReadPreamble::Auto)
        .from_reader(Cursor::new(bytes))
        .unwrap();
    assert_eq!(field(&out_obj, tags::PATIENT_SEX), original_sex);

    let _ = std::fs::remove_file(&out_path);
}

/// --in-place rewrites the given file and refuses to run against stdin.
#[test]
fn in_place_rewrites_and_rejects_stdin() {
    // copy the fixture to a temp file, then rewrite it in place
    let tmp = std::env::temp_dir().join(format!("deid_cli_inplace_{}.dcm", std::process::id()));
    std::fs::copy(FIXTURE, &tmp).unwrap();

    let status = Command::new(BIN)
        .args(["--in-place", tmp.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(status.success());
    assert_ne!(
        patient_name(&std::fs::read(&tmp).unwrap()).as_deref(),
        Some("ANDREWS^ROBERT")
    );
    let _ = std::fs::remove_file(&tmp);

    // --in-place with stdin input is an error
    let out = Command::new(BIN)
        .args(["--in-place", "-"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
}
