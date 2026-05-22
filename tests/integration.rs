//! Behavioral tests, focused on the sequence-handling fix that motivated the port.

use dicom_core::value::{DataSetSequence, Value};
use dicom_core::{DataElement, PrimitiveValue, Tag, VR};
use dicom_deidentify::{Deidentify, ProfileOption};
use dicom_dictionary_std::tags;
use dicom_object::InMemDicomObject;

fn el(tag: Tag, vr: VR, value: &str) -> DataElement<InMemDicomObject> {
    DataElement::new(tag, vr, PrimitiveValue::from(value))
}

fn seq(tag: Tag, items: Vec<InMemDicomObject>) -> DataElement<InMemDicomObject> {
    DataElement::new(tag, VR::SQ, Value::from(DataSetSequence::from(items)))
}

fn str_of(obj: &InMemDicomObject, tag: Tag) -> Option<String> {
    obj.get(tag)
        .and_then(|e| e.value().to_str().ok())
        .map(|c| c.trim().trim_end_matches('\0').trim().to_string())
}

fn seq_len(obj: &InMemDicomObject, tag: Tag) -> Option<usize> {
    obj.get(tag)
        .and_then(|e| e.value().items())
        .map(|i| i.len())
}

// (0008,1120) Referenced Patient Sequence — Basic Profile action X.
const REF_PATIENT_SEQ: Tag = Tag(0x0008, 0x1120);
// (0040,A730) Content Sequence — Basic Profile action D.
const CONTENT_SEQ: Tag = Tag(0x0040, 0xA730);
// (0008,1115) Referenced Series Sequence — NOT in Table E.1-1.
const REF_SERIES_SEQ: Tag = Tag(0x0008, 0x1115);
// A private (odd group) sequence — matched by the odd-group rule (action X).
const PRIVATE_SEQ: Tag = Tag(0x0009, 0x1010);

/// The core bug: a sequence whose action is `X` must be REMOVED, not recursed into.
/// The original Scala code kept it and only scrubbed known children.
#[test]
fn x_action_sequence_is_removed_entirely() {
    let item = InMemDicomObject::from_element_iter([
        el(tags::PATIENT_NAME, VR::PN, "SECRET^PATIENT"),
        // an attribute with no de-id rule — would have survived under the old behavior
        el(Tag(0x0009, 0x1001), VR::LO, "private leak"),
    ]);
    let mut obj = InMemDicomObject::from_element_iter([seq(REF_PATIENT_SEQ, vec![item])]);

    Deidentify::new().deidentify(&mut obj).unwrap();

    assert!(
        obj.get(REF_PATIENT_SEQ).is_none(),
        "X-action sequence should be removed entirely"
    );
}

/// A private (odd-group) sequence is matched by the odd-group rule (X) and removed,
/// including its otherwise-unreachable contents.
#[test]
fn private_sequence_is_removed() {
    let item = InMemDicomObject::from_element_iter([el(Tag(0x0009, 0x1011), VR::LO, "private")]);
    let mut obj = InMemDicomObject::from_element_iter([seq(PRIVATE_SEQ, vec![item])]);

    Deidentify::new().deidentify(&mut obj).unwrap();

    assert!(obj.get(PRIVATE_SEQ).is_none());
}

/// A `D`/`Z` sequence is replaced with a zero-length (empty) sequence.
#[test]
fn dummy_action_sequence_is_emptied() {
    let item = InMemDicomObject::from_element_iter([el(tags::PATIENT_NAME, VR::PN, "SECRET")]);
    let mut obj = InMemDicomObject::from_element_iter([seq(CONTENT_SEQ, vec![item])]);

    Deidentify::new().deidentify(&mut obj).unwrap();

    assert_eq!(
        seq_len(&obj, CONTENT_SEQ),
        Some(0),
        "D-action sequence should be present but empty"
    );
}

/// A sequence with no matching rule is kept, but recursed into so nested *listed* PHI
/// (here Patient's Name, action Z) is still scrubbed — at arbitrary depth.
#[test]
fn unmatched_sequence_is_recursed_and_nested_phi_scrubbed() {
    let deep_item = InMemDicomObject::from_element_iter([
        el(tags::PATIENT_NAME, VR::PN, "DEEP^SECRET"),
        el(tags::MODALITY, VR::CS, "CT"), // not PHI; should be preserved
    ]);
    let middle_item = InMemDicomObject::from_element_iter([seq(REF_SERIES_SEQ, vec![deep_item])]);
    let mut obj = InMemDicomObject::from_element_iter([seq(REF_SERIES_SEQ, vec![middle_item])]);

    Deidentify::new().deidentify(&mut obj).unwrap();

    // outer + nested containers survive
    assert_eq!(seq_len(&obj, REF_SERIES_SEQ), Some(1));
    let middle = &obj.get(REF_SERIES_SEQ).unwrap().value().items().unwrap()[0];
    let deep = &middle.get(REF_SERIES_SEQ).unwrap().value().items().unwrap()[0];

    // nested PHI was scrubbed, non-PHI preserved
    assert_ne!(
        str_of(deep, tags::PATIENT_NAME).as_deref(),
        Some("DEEP^SECRET")
    );
    assert_eq!(str_of(deep, tags::MODALITY).as_deref(), Some("CT"));
}

/// Top-level scalar de-identification: keep-list, dummies, and the Z/D dummy behavior.
#[test]
fn scalar_attributes_are_handled() {
    let mut obj = InMemDicomObject::from_element_iter([
        el(tags::PATIENT_NAME, VR::PN, "DOE^JOHN"),
        el(tags::PATIENT_ID, VR::LO, "MRN-12345"),
        el(tags::PATIENT_SEX, VR::CS, "M"),
    ]);

    Deidentify::new()
        .keep([tags::PATIENT_SEX])
        .with_dummies("removed", std::collections::HashMap::new())
        .deidentify(&mut obj)
        .unwrap();

    assert_eq!(str_of(&obj, tags::PATIENT_NAME).as_deref(), Some("removed"));
    assert_eq!(str_of(&obj, tags::PATIENT_ID).as_deref(), Some("removed"));
    assert_eq!(str_of(&obj, tags::PATIENT_SEX).as_deref(), Some("M")); // kept
}

/// UID action remaps consistently within a run (so cross-references stay intact).
#[test]
fn uid_action_remaps_consistently() {
    let original = "1.2.840.10008.5.1.4.1.1.4";
    let mut obj = InMemDicomObject::from_element_iter([
        el(tags::SOP_INSTANCE_UID, VR::UI, original),
        // a reference elsewhere to the same UID should map identically
        el(tags::REFERENCED_SOP_INSTANCE_UID, VR::UI, original),
    ]);

    Deidentify::new().deidentify(&mut obj).unwrap();

    let new_instance = str_of(&obj, tags::SOP_INSTANCE_UID).unwrap();
    let new_ref = str_of(&obj, tags::REFERENCED_SOP_INSTANCE_UID).unwrap();
    assert_ne!(new_instance, original);
    assert_eq!(
        new_instance, new_ref,
        "same source UID must map identically"
    );
}

/// Date shifting via a special handler preserves intervals (the Scala test pattern).
#[test]
fn date_shift_preserves_intervals() {
    let mut obj = InMemDicomObject::from_element_iter([
        el(tags::PATIENT_BIRTH_DATE, VR::DA, "19800101"),
        el(tags::STUDY_DATE, VR::DA, "20200701"),
    ]);

    Deidentify::new()
        .add_special_handler(Box::new(|obj, tag, dsf, _tsf| {
            let vr = match obj.get(tag) {
                Some(e) => e.vr(),
                None => return false,
            };
            if vr == VR::DA {
                if let Some(s) = obj.get(tag).and_then(|e| e.value().to_str().ok()) {
                    if let Ok(d) = chrono::NaiveDate::parse_from_str(s.trim(), "%Y%m%d") {
                        obj.put_str(tag, VR::DA, dsf(d).format("%Y%m%d").to_string());
                        return true;
                    }
                }
            }
            false
        }))
        .deidentify(&mut obj)
        .unwrap();

    let birth = chrono::NaiveDate::parse_from_str(
        &str_of(&obj, tags::PATIENT_BIRTH_DATE).unwrap(),
        "%Y%m%d",
    )
    .unwrap();
    let study =
        chrono::NaiveDate::parse_from_str(&str_of(&obj, tags::STUDY_DATE).unwrap(), "%Y%m%d")
            .unwrap();

    // birth date was the reference -> maps to the epoch; interval preserved
    assert_eq!(birth, chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap());
    assert_eq!(
        (study - birth).num_days(),
        (chrono::NaiveDate::from_ymd_opt(2020, 7, 1).unwrap()
            - chrono::NaiveDate::from_ymd_opt(1980, 1, 1).unwrap())
        .num_days()
    );
}

/// The embedded profile table parses and resolves as expected.
#[test]
fn profile_table_loads() {
    let entries = dicom_deidentify::load_profile().unwrap();
    assert_eq!(entries.len(), 426);
}

/// End-to-end against the real `test01.dcm` fixture (mirrors the Scala `test01`), and
/// verifies file-meta reconciliation after UID remapping.
#[test]
fn end_to_end_on_real_file() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/test01.dcm");
    let mut obj = dicom_object::open_file(path).expect("fixture should parse");

    let original_id = str_of(&obj, tags::PATIENT_ID).unwrap();
    let original_study_date = str_of(&obj, tags::STUDY_DATE).unwrap();
    let original_sop = str_of(&obj, tags::SOP_INSTANCE_UID).unwrap();

    let mut dummies = std::collections::HashMap::new();
    dummies.insert(tags::PATIENT_NAME, "JOHN^DOE".to_string());

    Deidentify::new()
        .keep([tags::PATIENT_SEX, tags::PATIENT_SIZE, tags::PATIENT_WEIGHT])
        .with_dummies("removed", dummies)
        .with_options([ProfileOption::Basic, ProfileOption::RetainDeviceIdent])
        .deidentify_file(&mut obj)
        .unwrap();

    // PatientName -> configured dummy; PatientID (Z) -> scrubbed; StudyDate (Z) -> scrubbed.
    assert_eq!(
        str_of(&obj, tags::PATIENT_NAME).as_deref(),
        Some("JOHN^DOE")
    );
    assert_ne!(
        str_of(&obj, tags::PATIENT_ID).as_deref(),
        Some(original_id.as_str())
    );
    assert_ne!(
        str_of(&obj, tags::STUDY_DATE).as_deref(),
        Some(original_study_date.as_str())
    );

    // SOPInstanceUID (U) was remapped...
    let new_sop = str_of(&obj, tags::SOP_INSTANCE_UID).unwrap();
    assert_ne!(new_sop, original_sop);
    // ...and the file-meta group was reconciled to match the dataset.
    assert_eq!(
        obj.meta()
            .media_storage_sop_instance_uid
            .trim_end_matches('\0'),
        new_sop
    );

    // The result must serialize to a valid DICOM file and read back unchanged. Remapping
    // UIDs changes the meta group length, so this guards against a stale group length
    // (which silently corrupts the dataset offset on write).
    let mut buf = Vec::new();
    obj.write_all(&mut buf).expect("write de-identified file");
    let reread =
        dicom_object::from_reader(std::io::Cursor::new(buf)).expect("output must be re-readable");
    assert_eq!(
        str_of(&reread, tags::PATIENT_NAME).as_deref(),
        Some("JOHN^DOE")
    );
    assert_eq!(
        reread.meta().transfer_syntax(),
        obj.meta().transfer_syntax()
    );
}

/// Profile options override the basic profile where they speak (Retain UIDs keeps UIDs).
#[test]
fn retain_uids_option_keeps_uids() {
    let original = "1.2.840.10008.5.1.4.1.1.4";
    let mut obj =
        InMemDicomObject::from_element_iter([el(tags::SOP_INSTANCE_UID, VR::UI, original)]);

    Deidentify::new()
        .with_options([ProfileOption::Basic, ProfileOption::RetainUids])
        .deidentify(&mut obj)
        .unwrap();

    assert_eq!(
        str_of(&obj, tags::SOP_INSTANCE_UID).as_deref(),
        Some(original)
    );
}
