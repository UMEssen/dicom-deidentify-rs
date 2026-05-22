//! DICOM de-identification per DICOM PS3.15 / Supplement 142 (Table E.1-1).
//!
//! A Rust port of the Scala library `de.stereotypez.Deidentify`, built on
//! [`dicom-rs`](https://docs.rs/dicom-object). Compared to the original it fixes the
//! handling of sequence (`SQ`) attributes — the Scala version unconditionally recursed
//! into every sequence and never applied a sequence's own action code, so e.g. private
//! sequences that should be removed were instead kept (see [`Deidentify`]).
//!
//! ```no_run
//! use dicom_deidentify::{Deidentify, ProfileOption};
//! use dicom_object::open_file;
//! use dicom_dictionary_std::tags;
//!
//! let mut obj = open_file("input.dcm").unwrap();
//! Deidentify::new()
//!     .keep([tags::PATIENT_SEX, tags::PATIENT_SIZE, tags::PATIENT_WEIGHT])
//!     .with_options([ProfileOption::Basic, ProfileOption::RetainLongModifDates])
//!     .deidentify_file(&mut obj)
//!     .unwrap();
//! obj.write_to_file("output.dcm").unwrap();
//! ```

mod action;
mod deidentify;
mod error;
mod matcher;
mod profile;
mod uid;
mod vr;

pub use action::{ActionCode, EffectiveAction};
pub use deidentify::{CleaningFn, DateShifter, Deidentify, SpecialHandler, TimeShifter};
pub use error::{DeidentifyError, Result};
pub use matcher::Matcher;
pub use profile::{load_profile, ProfileAttribute, ProfileEntry, ProfileOption, PROFILE};
pub use uid::{name_based_uid, UidMapper, UUID_ROOT};
pub use vr::{classify, VrClass};
