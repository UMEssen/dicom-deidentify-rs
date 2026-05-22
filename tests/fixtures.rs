//! End-to-end tests against real public DICOM sample files (the pydicom `CT_small` /
//! `MR_small` fixtures, Explicit VR Little Endian). We inject distinctive fake PHI into a
//! spread of attributes — including a private tag and a nested sequence — then verify it
//! is all scrubbed and that the de-identified bytes are a valid DICOM file with no trace
//! of the injected PHI anywhere in the stream.

use dicom_core::value::{DataSetSequence, Value};
use dicom_core::{DataElement, PrimitiveValue, Tag, VR};
use dicom_deidentify::Deidentify;
use dicom_dictionary_std::tags;
use dicom_object::{FileDicomObject, InMemDicomObject};

/// A string that does not occur in the fixtures; we assert it never survives.
const SENT: &str = "PHISENTINELXYZZY";

const PRIVATE_TAG: Tag = Tag(0x0009, 0x1001); // odd group -> removed by the odd-group rule
const UNMATCHED_SEQ: Tag = Tag(0x0008, 0x1115); // Referenced Series Sequence, not in Table E.1-1

fn str_of(obj: &InMemDicomObject, tag: Tag) -> Option<String> {
    obj.get(tag)
        .and_then(|e| e.value().to_str().ok())
        .map(|c| c.trim().trim_end_matches('\0').trim().to_string())
}

/// Stuff fake PHI carrying [`SENT`] into a range of attributes and a nested sequence.
fn inject_phi(obj: &mut InMemDicomObject) {
    let mut put = |tag: Tag, vr: VR, v: String| {
        obj.put(DataElement::new(tag, vr, PrimitiveValue::from(v)));
    };
    put(tags::PATIENT_NAME, VR::PN, format!("{SENT}^NAME")); // Z -> dummy
    put(tags::PATIENT_ID, VR::LO, format!("MRN-{SENT}")); // Z -> dummy
    put(tags::PATIENT_ADDRESS, VR::LO, format!("{SENT} Street 1")); // X -> removed
    put(tags::REFERRING_PHYSICIAN_NAME, VR::PN, format!("DR^{SENT}")); // Z -> dummy
    put(tags::INSTITUTION_NAME, VR::LO, format!("{SENT} Hospital")); // X/Z/D -> removed
    put(tags::PATIENT_COMMENTS, VR::LT, format!("seen {SENT}")); // X -> removed
    put(PRIVATE_TAG, VR::LO, format!("private {SENT}")); // odd group -> removed

    // PHI nested inside a sequence with no de-id rule: must be recursed into and scrubbed.
    let item = InMemDicomObject::from_element_iter([DataElement::new(
        tags::PATIENT_NAME,
        VR::PN,
        PrimitiveValue::from(format!("{SENT}^NESTED")),
    )]);
    obj.put(DataElement::new(
        UNMATCHED_SEQ,
        VR::SQ,
        Value::from(DataSetSequence::from(vec![item])),
    ));
}

fn bytes_contain(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}

/// Inject PHI, de-identify, and assert everything was scrubbed and the result is a clean,
/// re-readable DICOM file with no trace of the sentinel.
fn assert_deidentified(path: &str) {
    let mut obj = dicom_object::open_file(path).expect("fixture should parse");

    // sanity: the fixture itself must not already contain our sentinel
    let mut raw = Vec::new();
    obj.write_all(&mut raw).unwrap();
    assert!(
        !bytes_contain(&raw, SENT),
        "fixture unexpectedly contains sentinel"
    );

    let original_sop = str_of(&obj, tags::SOP_INSTANCE_UID);
    let original_study_uid = str_of(&obj, tags::STUDY_INSTANCE_UID);
    let original_modality = str_of(&obj, tags::MODALITY);

    inject_phi(&mut obj);
    Deidentify::new()
        .deidentify_file(&mut obj)
        .expect("de-identification should succeed");

    // replaced (Z) attributes no longer carry the sentinel
    assert_eq!(str_of(&obj, tags::PATIENT_NAME).as_deref(), Some("dummy"));
    assert_eq!(str_of(&obj, tags::PATIENT_ID).as_deref(), Some("dummy"));
    assert_eq!(
        str_of(&obj, tags::REFERRING_PHYSICIAN_NAME).as_deref(),
        Some("dummy")
    );

    // removed (X / X/Z/D) attributes are gone
    assert!(obj.get(tags::PATIENT_ADDRESS).is_none());
    assert!(obj.get(tags::INSTITUTION_NAME).is_none());
    assert!(obj.get(tags::PATIENT_COMMENTS).is_none());
    assert!(
        obj.get(PRIVATE_TAG).is_none(),
        "private tag must be removed"
    );

    // UIDs (U) were remapped...
    assert_ne!(str_of(&obj, tags::SOP_INSTANCE_UID), original_sop);
    assert_ne!(str_of(&obj, tags::STUDY_INSTANCE_UID), original_study_uid);
    // ...but non-identifying data (Modality, no rule) is preserved
    assert_eq!(str_of(&obj, tags::MODALITY), original_modality);

    // the unmatched sequence is kept but its nested PHI was scrubbed
    let nested = &obj
        .get(UNMATCHED_SEQ)
        .expect("unmatched sequence should be kept")
        .value()
        .items()
        .expect("should be a sequence")[0];
    assert_ne!(
        str_of(nested, tags::PATIENT_NAME).as_deref(),
        Some(&*format!("{SENT}^NESTED"))
    );

    // strongest check: serialize and confirm the sentinel appears nowhere, and that the
    // output is a valid DICOM file that reads back de-identified.
    let mut out = Vec::new();
    obj.write_all(&mut out).expect("write de-identified file");
    assert!(
        !bytes_contain(&out, SENT),
        "injected PHI leaked into the de-identified output"
    );

    let reread: FileDicomObject<InMemDicomObject> =
        dicom_object::from_reader(std::io::Cursor::new(out)).expect("output must be re-readable");
    assert_eq!(
        str_of(&reread, tags::PATIENT_NAME).as_deref(),
        Some("dummy")
    );
    assert_eq!(
        reread.meta().transfer_syntax(),
        obj.meta().transfer_syntax()
    );
}

#[test]
fn ct_small_injected_phi_is_removed() {
    // Explicit VR Little Endian; this fixture also contains a sequence.
    assert_deidentified(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/CT_small.dcm"
    ));
}

#[test]
fn mr_small_injected_phi_is_removed() {
    // Explicit VR Little Endian; no sequences.
    assert_deidentified(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/MR_small.dcm"
    ));
}

/// UID remapping is deterministic, so the same source UID maps identically across
/// separate de-identification runs — references between instances of a study stay intact.
#[test]
fn uid_remapping_is_stable_across_runs() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/CT_small.dcm");

    let mut a = dicom_object::open_file(path).unwrap();
    Deidentify::new().deidentify_file(&mut a).unwrap();

    let mut b = dicom_object::open_file(path).unwrap();
    Deidentify::new().deidentify_file(&mut b).unwrap();

    assert_eq!(
        str_of(&a, tags::STUDY_INSTANCE_UID),
        str_of(&b, tags::STUDY_INSTANCE_UID)
    );
    assert_eq!(
        str_of(&a, tags::SOP_INSTANCE_UID),
        str_of(&b, tags::SOP_INSTANCE_UID)
    );
}
