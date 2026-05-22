# dicom-deidentify (Rust)

A Rust port of the Scala `de.stereotypez.Deidentify` library. De-identifies DICOM
datasets per [DICOM PS3.15 / Supplement 142, Table E.1-1](http://dicom.nema.org/medical/dicom/current/output/html/part15.html#table_E.1-1),
built on [`dicom-rs`](https://github.com/Enet4/dicom-rs).

It ships both as a **library** and as a **command-line tool** (`dicom-deidentify`).

## Command-line tool

Install the binary (enabled by default via the `cli` feature):

```bash
cargo install --git https://github.com/UMEssen/dicom-deidentify-rs
# or, from a checkout:
cargo build --release   # produces target/release/dicom-deidentify
```

Usage:

```
dicom-deidentify [OPTIONS] [INPUT] [OUTPUT]

Arguments:
  [INPUT]   Input DICOM file, or - to read from stdin   [default: -]
  [OUTPUT]  Output DICOM file, or - to write to stdout  [default: -]

Options:
  -i, --in-place          Overwrite the input file in place (file input only)
  -k, --keep <TAG>        Keep a tag unchanged; keyword (PatientSex) or tag
                          ((0010,0040) / 0010,0040 / 00100040). Repeatable.
  -r, --retain <OPTION>   Enable a Supplement 142 retain/clean profile option
                          on top of the basic profile. Repeatable.
      --dummy <STR>       Replacement value for removed strings [default: removed]
  -h, --help
  -V, --version
```

### De-identify local files

```bash
# input file -> output file
dicom-deidentify input.dcm clean.dcm

# overwrite in place
dicom-deidentify --in-place scan.dcm

# keep some attributes, and retain long modified dates
dicom-deidentify -k PatientSex -k PatientWeight -r long-modif-dates in.dcm out.dcm
```

### Pipe bytes through the tool

Because it reads stdin and writes stdout, you can stream bytes straight from another
process (the input may be a full DICOM file *with* the 128-byte preamble — it is
auto-detected):

```bash
# de-identify a remote instance fetched with curl, without touching disk
curl -s https://dicom.host/studies/1/instances/1/file | dicom-deidentify > clean.dcm

# explicit stdin/stdout markers are also fine
curl -s https://dicom.host/.../file | dicom-deidentify - - | storescu pacs 104 -

# de-identify every file in a directory
for f in *.dcm; do dicom-deidentify --in-place "$f"; done
```

`--retain` option values: `safe-private`, `uids`, `device-ident`, `inst-ident`,
`patient-chars`, `long-full-dates`, `long-modif-dates`, `clean-desc`,
`clean-struct-cont`, `clean-graph`.

## Burned-in text / PHI detection

Tag-based de-identification does **not** touch pixel data, so PHI burned into the image
(patient name overlays, ultrasound banners, secondary-capture screenshots) survives. The
optional [`phi-text-detector`](crates/phi-text-detector) workspace crate flags such images
using a PaddleOCR DB **text detector** (detection only, no OCR) run via ONNX Runtime.

The models are not committed; fetch them once (verifies SHA-256):

```bash
bash scripts/fetch-model.sh   # downloads the detector + recognizer ONNX models
```

### As a screening step in de-identification

Build the de-id CLI with the `text-detection` feature, then choose what happens when an
image looks like it carries burned-in text:

```bash
cargo build --release --features text-detection

# warn but still write the de-identified file
dicom-deidentify --detect-text warn  --detector-model path/to/ppocr_det.onnx in.dcm out.dcm

# skip (write no output) for flagged images; exit code 3 signals a skip
dicom-deidentify --detect-text skip  --detector-model path/to/ppocr_det.onnx in.dcm out.dcm
```

`--detect-text off` (the default) disables detection entirely; the feature is opt-in so
the core library never pulls in ONNX Runtime.

### Redacting burned-in PHI

`--detect-text redact` goes further: it **reads** each detected text region with an OCR
recognizer, classifies it with a local sensitivity filter, and blacks out (in the pixel
data) the regions whose text is sensitive — names, MRNs, accession numbers, dates, SSNs,
phone numbers, etc. Everything runs offline; the recognized text never leaves the machine.

```bash
dicom-deidentify --detect-text redact \
  --detector-model   path/to/ppocr_det.onnx \
  --recognizer-model path/to/ppocr_rec.onnx \
  --ocr-dict         path/to/ppocr_keys_v1.txt \
  in.dcm out.dcm

# black out *every* detected text region regardless of content (max recall)
dicom-deidentify --detect-text redact --redact-all-text ... in.dcm out.dcm
```

Redaction supports uncompressed transfer syntaxes (it rewrites the raw pixel data and
lets dicom-rs re-encode in the file's byte order); compressed pixel data is rejected
(fail-closed). The same capability is available programmatically via
`phi_text_detector::RedactionPipeline`.

> Note: OCR + a rules-based filter is a screening aid, not a guarantee. Recognition of
> low-resolution or stylized burned-in text is imperfect; use `--redact-all-text` when you
> want to remove all detected text rather than only what the filter recognizes as PHI.

### Standalone screening tool

`phi-screen` screens images or DICOM files directly and emits JSON (`safe` / `review` /
`unsafe`, with text boxes):

```bash
phi-screen --model ppocr_det.onnx scan.dcm
phi-screen --model ppocr_det.onnx ./dicom-dir --jsonl results.jsonl   # batch
```

The decision combines detected text with metadata (`BurnedInAnnotation`, modality,
secondary-capture SOP class) and is **fail-closed**: when rendering or inference fails, or
metadata is ambiguous, the image is flagged for `review` rather than passed as safe.

## Library usage

```rust
use dicom_deidentify::{Deidentify, ProfileOption};
use dicom_object::open_file;
use dicom_dictionary_std::tags;

let mut obj = open_file("input.dcm")?;

Deidentify::new()
    .keep([tags::PATIENT_SEX, tags::PATIENT_SIZE, tags::PATIENT_WEIGHT])
    .with_options([ProfileOption::Basic, ProfileOption::RetainLongModifDates])
    .deidentify_file(&mut obj)?;        // dataset + file-meta

obj.write_to_file("deidentified.dcm")?;
```

The builder mirrors the Scala API: `keep`, `with_options`, `add_special_handler`,
`with_dummies`, `with_cleaning_fn`, `with_uid_mapper`, and
`with_reference_date` / `with_reference_time` / `with_date_shift` / `with_time_shift`.

### UID consistency

The `U` action replaces UIDs deterministically (name-based, under the `2.25.` root by
default) via a [`UidMapper`]. Reuse one `Deidentify` (or pass a shared mapper with
`with_uid_mapper`) across all instances of a study/series so cross-references stay intact.

## Build & test

```bash
cargo build
cargo test
```

The command-line tool is behind the default `cli` feature. To use the crate as a pure
library (without the `clap` dependency), disable default features:

```toml
dicom-deidentify = { version = "0.1", default-features = false }
```

The DICOM PS3.15 table is embedded from `resources/deidentify.json` (originally copied
from the Scala [`DicomDeidentify`](https://github.com/UMEssen/DicomDeidentify) project's
`src/main/resources/deidentify.json`; keep it in sync if the upstream table changes).
