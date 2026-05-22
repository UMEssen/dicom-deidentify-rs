//! Local, offline detection of sensitive text (PHI/PII).
//!
//! Deliberately rules-based so no text ever leaves the machine — the recognized text *is*
//! the PHI we are trying to remove. The default [`RuleBasedFilter`] errs toward flagging
//! (recall over precision): for burned-in text in clinical images, a missed identifier is
//! worse than an over-redacted label.

use regex::Regex;

/// Outcome of checking a piece of text.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct SensitivityVerdict {
    pub sensitive: bool,
    /// Which categories matched (e.g. `"date"`, `"mrn_or_id"`, `"name"`).
    pub categories: Vec<String>,
}

/// Anything that can classify a string as sensitive. Swappable (e.g. for a future
/// model-based or remote backend) and mockable in tests.
pub trait SensitivityFilter {
    fn is_sensitive(&self, text: &str) -> SensitivityVerdict;
}

/// Rules/heuristics covering the identifiers commonly burned into medical images.
pub struct RuleBasedFilter {
    rules: Vec<(&'static str, Regex)>,
    keywords: Vec<&'static str>,
}

impl Default for RuleBasedFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl RuleBasedFilter {
    pub fn new() -> Self {
        let rules = vec![
            // SSN
            ("ssn", Regex::new(r"\b\d{3}-\d{2}-\d{4}\b").unwrap()),
            // phone numbers
            (
                "phone",
                Regex::new(r"(\+?\d{1,3}[ .-]?)?\(?\d{3}\)?[ .-]?\d{3}[ .-]?\d{4}\b").unwrap(),
            ),
            // dates: 2020-07-01, 01/07/2020, 07.01.2020, and DICOM-style 20200701
            (
                "date",
                Regex::new(
                    r"\b(\d{4}[-/.]\d{1,2}[-/.]\d{1,2}|\d{1,2}[-/.]\d{1,2}[-/.]\d{2,4}|(19|20)\d{6})\b",
                )
                .unwrap(),
            ),
            // DICOM person-name style: SURNAME^GIVEN
            ("name", Regex::new(r"[A-Za-z]{2,}\^[A-Za-z]{2,}").unwrap()),
            // "LAST, FIRST"
            ("name", Regex::new(r"\b[A-Z][a-zA-Z]+,\s+[A-Z][a-zA-Z]+\b").unwrap()),
            // long digit/alnum runs that look like MRNs / accession / IDs
            ("mrn_or_id", Regex::new(r"\b[A-Za-z]*\d{5,}[A-Za-z]*\b").unwrap()),
        ];
        // PHI-indicating labels (case-insensitive substring match)
        let keywords = vec![
            "patient",
            "name",
            "mrn",
            "accession",
            "acc#",
            "acc:",
            "dob",
            "d.o.b",
            "ssn",
            "birth",
            "physician",
            "hospital",
            "clinic",
            "medical record",
        ];
        RuleBasedFilter { rules, keywords }
    }
}

impl SensitivityFilter for RuleBasedFilter {
    fn is_sensitive(&self, text: &str) -> SensitivityVerdict {
        let mut categories = Vec::new();
        for (cat, re) in &self.rules {
            if re.is_match(text) && !categories.iter().any(|c| c == cat) {
                categories.push((*cat).to_string());
            }
        }
        let lower = text.to_ascii_lowercase();
        if self.keywords.iter().any(|k| lower.contains(k))
            && !categories.iter().any(|c| c == "keyword")
        {
            categories.push("keyword".to_string());
        }
        categories.sort();
        SensitivityVerdict {
            sensitive: !categories.is_empty(),
            categories,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter() -> RuleBasedFilter {
        RuleBasedFilter::new()
    }

    fn cats(text: &str) -> Vec<String> {
        filter().is_sensitive(text).categories
    }

    #[test]
    fn flags_dicom_style_name() {
        let v = filter().is_sensitive("DOE^JOHN");
        assert!(v.sensitive);
        assert!(v.categories.contains(&"name".to_string()));
    }

    #[test]
    fn flags_mrn_and_keyword() {
        let v = filter().is_sensitive("MRN 00123456");
        assert!(v.sensitive);
        assert!(v.categories.contains(&"mrn_or_id".to_string()));
        assert!(v.categories.contains(&"keyword".to_string()));
    }

    #[test]
    fn flags_dates() {
        assert!(filter().is_sensitive("2020-07-01").sensitive);
        assert!(filter().is_sensitive("Study 20200701").sensitive);
        assert!(filter().is_sensitive("07/01/2020").sensitive);
    }

    #[test]
    fn flags_ssn_and_phone() {
        assert!(cats("123-45-6789").contains(&"ssn".to_string()));
        assert!(cats("(555) 123-4567").contains(&"phone".to_string()));
    }

    #[test]
    fn benign_label_is_not_sensitive() {
        // orientation / scale markers should not trip the filter
        assert!(!filter().is_sensitive("R").sensitive);
        assert!(!filter().is_sensitive("10 cm").sensitive);
        assert!(!filter().is_sensitive("AP").sensitive);
    }
}
