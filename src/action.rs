use serde::Deserialize;

/// A DICOM Supplement 142 (PS3.15 Table E.1-1) action code describing what must
/// happen to an attribute value.
///
/// The combined codes (`X/Z`, `X/D`, …) express "do X *unless* Z/D is required to
/// maintain IOD conformance". This library has no IOD model, so — like the original
/// Scala implementation — it resolves each combined code to a single concrete action
/// (see [`ActionCode::effective`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub enum ActionCode {
    /// remove
    #[serde(rename = "X")]
    X,
    /// replace with a zero-length value
    #[serde(rename = "Z")]
    Z,
    /// clean: replace with a value of similar meaning, free of identifying information
    #[serde(rename = "C")]
    C,
    /// replace with a non-zero-length dummy value
    #[serde(rename = "D")]
    D,
    /// keep (unchanged for non-sequences; *contents cleaned* for sequences)
    #[serde(rename = "K")]
    K,
    /// replace with an internally consistent UID
    #[serde(rename = "U")]
    U,
    /// X unless Z, or replacement of contained instance UIDs, is required
    #[serde(rename = "X/Z/U*")]
    XZUStar,
    /// X unless Z or D is required
    #[serde(rename = "X/Z/D")]
    XZD,
    /// X unless Z is required
    #[serde(rename = "X/Z")]
    XZ,
    /// X unless D is required
    #[serde(rename = "X/D")]
    XD,
    /// Z unless D is required
    #[serde(rename = "Z/D")]
    ZD,
}

impl ActionCode {
    /// Resolve a (possibly combined) code to the single concrete action this library
    /// applies. Mirrors the cleaning-function mapping of the Scala implementation:
    /// the `X/*` family resolves to `X`, the `Z/D` and `D`-bearing families to `D`.
    pub fn effective(self) -> EffectiveAction {
        use ActionCode::*;
        match self {
            X | XZ | XD | XZD | XZUStar => EffectiveAction::Remove,
            Z | D | ZD => EffectiveAction::Dummy,
            C => EffectiveAction::Clean,
            K => EffectiveAction::Keep,
            U => EffectiveAction::Uid,
        }
    }
}

/// The concrete action applied to an attribute once combined codes are resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EffectiveAction {
    /// Remove the attribute entirely (`X` family).
    Remove,
    /// Replace with a dummy / zero-length value consistent with the VR (`Z`, `D`, `Z/D`).
    Dummy,
    /// Clean — replace with a value of similar meaning (`C`).
    Clean,
    /// Keep the value; for sequences, clean the contents (`K`).
    Keep,
    /// Replace with an internally consistent UID (`U`).
    Uid,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_codes_resolve_to_concrete_actions() {
        assert_eq!(ActionCode::X.effective(), EffectiveAction::Remove);
        assert_eq!(ActionCode::XZ.effective(), EffectiveAction::Remove);
        assert_eq!(ActionCode::XZUStar.effective(), EffectiveAction::Remove);
        assert_eq!(ActionCode::Z.effective(), EffectiveAction::Dummy);
        assert_eq!(ActionCode::ZD.effective(), EffectiveAction::Dummy);
        assert_eq!(ActionCode::D.effective(), EffectiveAction::Dummy);
        assert_eq!(ActionCode::C.effective(), EffectiveAction::Clean);
        assert_eq!(ActionCode::K.effective(), EffectiveAction::Keep);
        assert_eq!(ActionCode::U.effective(), EffectiveAction::Uid);
    }

    #[test]
    fn deserializes_slash_codes() {
        assert_eq!(
            serde_json::from_str::<ActionCode>("\"X/Z/U*\"").unwrap(),
            ActionCode::XZUStar
        );
        assert_eq!(
            serde_json::from_str::<ActionCode>("\"Z/D\"").unwrap(),
            ActionCode::ZD
        );
    }
}
