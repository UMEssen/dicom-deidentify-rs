# dicom-deidentify (Rust)

A Rust port of the Scala `de.stereotypez.Deidentify` library. De-identifies DICOM
datasets per [DICOM PS3.15 / Supplement 142, Table E.1-1](http://dicom.nema.org/medical/dicom/current/output/html/part15.html#table_E.1-1),
built on [`dicom-rs`](https://github.com/Enet4/dicom-rs).

## Usage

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

The DICOM PS3.15 table is embedded from `resources/deidentify.json` (originally copied
from the Scala [`DicomDeidentify`](https://github.com/UMEssen/DicomDeidentify) project's
`src/main/resources/deidentify.json`; keep it in sync if the upstream table changes).
