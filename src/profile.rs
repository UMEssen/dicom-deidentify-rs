use crate::action::ActionCode;
use crate::error::Result;
use crate::matcher::Matcher;
use serde::Deserialize;
use std::sync::LazyLock;

/// One row of the DICOM PS3.15 Table E.1-1 confidentiality profile, deserialized from
/// the embedded `deidentify.json`. Each option column holds the action code that
/// *overrides* the basic profile when that option is enabled (or `None` if it does not).
#[derive(Debug, Clone, Deserialize)]
pub struct ProfileAttribute {
    #[serde(rename = "Attribute Name")]
    pub name: String,
    #[serde(rename = "Tag")]
    pub tag: String,
    #[serde(rename = "Basic Prof.")]
    pub basic_profile: ActionCode,
    #[serde(rename = "Rtn. Safe Priv. Opt.")]
    pub retain_safe_private: Option<ActionCode>,
    #[serde(rename = "Rtn. UIDs Opt.")]
    pub retain_uids: Option<ActionCode>,
    #[serde(rename = "Rtn. Dev. Id. Opt.")]
    pub retain_device_ident: Option<ActionCode>,
    #[serde(rename = "Rtn. Inst. Id. Opt.")]
    pub retain_inst_ident: Option<ActionCode>,
    #[serde(rename = "Rtn. Pat. Chars. Opt.")]
    pub retain_patient_chars: Option<ActionCode>,
    #[serde(rename = "Rtn. Long. Full Dates Opt.")]
    pub retain_long_full_dates: Option<ActionCode>,
    #[serde(rename = "Rtn. Long. Modif. Dates Opt.")]
    pub retain_long_modif_dates: Option<ActionCode>,
    #[serde(rename = "Clean Desc. Opt.")]
    pub clean_desc: Option<ActionCode>,
    #[serde(rename = "Clean Struct. Cont. Opt.")]
    pub clean_struct_cont: Option<ActionCode>,
    #[serde(rename = "Clean Graph. Opt.")]
    pub clean_graph: Option<ActionCode>,
}

/// A Supplement 142 profile option. [`ProfileOption::Basic`] is always applied as the
/// baseline; the others, when enabled, may override the basic action for some attributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileOption {
    Basic,
    RetainSafePrivate,
    RetainUids,
    RetainDeviceIdent,
    RetainInstIdent,
    RetainPatientChars,
    RetainLongFullDates,
    RetainLongModifDates,
    CleanDesc,
    CleanStructCont,
    CleanGraph,
}

impl ProfileOption {
    /// The action this option dictates for `attr`, or `None` if the option does not
    /// speak to that attribute (in which case a previously chosen action stands).
    pub fn resolve(&self, attr: &ProfileAttribute) -> Option<ActionCode> {
        match self {
            ProfileOption::Basic => Some(attr.basic_profile),
            ProfileOption::RetainSafePrivate => attr.retain_safe_private,
            ProfileOption::RetainUids => attr.retain_uids,
            ProfileOption::RetainDeviceIdent => attr.retain_device_ident,
            ProfileOption::RetainInstIdent => attr.retain_inst_ident,
            ProfileOption::RetainPatientChars => attr.retain_patient_chars,
            ProfileOption::RetainLongFullDates => attr.retain_long_full_dates,
            ProfileOption::RetainLongModifDates => attr.retain_long_modif_dates,
            ProfileOption::CleanDesc => attr.clean_desc,
            ProfileOption::CleanStructCont => attr.clean_struct_cont,
            ProfileOption::CleanGraph => attr.clean_graph,
        }
    }
}

/// A profile-table entry paired with its compiled tag matcher.
pub struct ProfileEntry {
    pub matcher: Matcher,
    pub attribute: ProfileAttribute,
}

const PROFILE_JSON: &str = include_str!("../resources/deidentify.json");

/// The parsed Table E.1-1, compiled once on first use. Panics if the embedded JSON is
/// malformed — it ships with the crate, so that is a build-time invariant, not a
/// runtime condition. Use [`load_profile`] if you want to handle the error explicitly.
pub static PROFILE: LazyLock<Vec<ProfileEntry>> =
    LazyLock::new(|| load_profile().expect("embedded deidentify.json must be valid"));

/// Parse the embedded profile table into matcher/attribute pairs.
pub fn load_profile() -> Result<Vec<ProfileEntry>> {
    let attrs: Vec<ProfileAttribute> = serde_json::from_str(PROFILE_JSON)?;
    attrs
        .into_iter()
        .map(|attribute| {
            let matcher = Matcher::parse(&attribute.tag)?;
            Ok(ProfileEntry { matcher, attribute })
        })
        .collect()
}
