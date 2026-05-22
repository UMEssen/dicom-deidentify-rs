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
