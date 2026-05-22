//! VR classification helpers.
//!
//! `dicom-core`'s [`VR`] has no `is_*` predicates (unlike dcm4che), so we provide the
//! coarse categories the cleaning logic needs. Ordering matters at the call site:
//! sequences and temporal types are checked before the generic string/numeric buckets.

use dicom_core::header::VR;

/// Broad category of a VR, used to choose how to dummy/clean a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VrClass {
    Sequence,
    /// DA / DT / TM — date, datetime, time.
    Temporal,
    /// PN — person name (handled like a string but called out, as in the Scala code).
    PersonName,
    /// Text/string-backed VRs.
    Text,
    /// Binary integer VRs.
    Integer,
    /// Binary floating-point VRs.
    Float,
    /// Other binary VRs (OB/OW/UN/…), carried as raw bytes.
    Binary,
}

pub fn classify(vr: VR) -> VrClass {
    use VR::*;
    match vr {
        SQ => VrClass::Sequence,
        DA | DT | TM => VrClass::Temporal,
        PN => VrClass::PersonName,
        AE | AS | CS | DS | IS | LO | LT | SH | ST | UC | UI | UR | UT => VrClass::Text,
        US | SS | UL | SL | UV | SV | AT => VrClass::Integer,
        FL | FD => VrClass::Float,
        OB | OW | OD | OF | OL | OV | UN => VrClass::Binary,
    }
}

#[inline]
pub fn is_temporal(vr: VR) -> bool {
    matches!(vr, VR::DA | VR::DT | VR::TM)
}
