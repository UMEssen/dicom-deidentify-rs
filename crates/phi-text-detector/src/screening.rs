//! PHI screening decision: combine DICOM metadata with text detection.

use crate::types::DetectionResult;

/// Overall screening verdict for an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PhiScreeningDecision {
    /// No evidence of burned-in PHI.
    Safe,
    /// Inconclusive — a human (or stricter processing) should look.
    Review,
    /// Strong evidence of burned-in PHI.
    Unsafe,
}

/// DICOM metadata relevant to burned-in-PHI risk.
#[derive(Debug, Clone, Default)]
pub struct MetadataFlags {
    /// `BurnedInAnnotation` (0028,0301): `Some(true)` = YES, `Some(false)` = NO, `None` = absent.
    pub burned_in_annotation: Option<bool>,
    /// `Modality` (0008,0060).
    pub modality: Option<String>,
    /// True if the SOP class / modality indicates a secondary capture or screenshot.
    pub secondary_capture: bool,
}

/// Configuration for the screening rules.
#[derive(Debug, Clone)]
pub struct ScreeningConfig {
    /// Modalities that frequently carry burned-in text (screened more strictly).
    pub high_risk_modalities: Vec<String>,
    /// Box confidence at or above which detected text is treated as strong evidence.
    pub strong_box_confidence: f32,
}

impl Default for ScreeningConfig {
    fn default() -> Self {
        ScreeningConfig {
            high_risk_modalities: [
                "US", "XA", "RF", "NM", "OT", "SC", "SR", "ES", "XC", "OP", "DOC",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            strong_box_confidence: 0.6,
        }
    }
}

impl ScreeningConfig {
    fn is_high_risk(&self, modality: &Option<String>) -> bool {
        modality
            .as_deref()
            .map(|m| self.high_risk_modalities.iter().any(|h| h == m))
            .unwrap_or(false)
    }
}

/// Combine metadata and (optional) detection into a decision. Errs toward `Review`
/// (fail-closed): absence of evidence is not treated as evidence of safety.
pub fn decide(
    cfg: &ScreeningConfig,
    meta: &MetadataFlags,
    detection: Option<&DetectionResult>,
) -> PhiScreeningDecision {
    // explicit YES, or strong detected text -> Unsafe
    let strong_text = detection
        .map(|d| {
            d.boxes
                .iter()
                .any(|b| b.confidence >= cfg.strong_box_confidence)
        })
        .unwrap_or(false);
    if meta.burned_in_annotation == Some(true) || strong_text {
        return PhiScreeningDecision::Unsafe;
    }

    // any weak text, secondary capture, or high-risk modality -> Review
    let any_text = detection.map(|d| d.has_text).unwrap_or(false);
    if any_text || meta.secondary_capture || cfg.is_high_risk(&meta.modality) {
        return PhiScreeningDecision::Review;
    }

    // explicit NO + nothing detected + not high-risk -> Safe; otherwise Review
    match meta.burned_in_annotation {
        Some(true) => PhiScreeningDecision::Unsafe, // handled above; here for exhaustiveness
        Some(false) => PhiScreeningDecision::Safe,
        // BurnedInAnnotation absent: absence does not prove safety, but with no other
        // signal and a detector having run, treat as Safe; if no detector ran, Review.
        None => {
            if detection.is_some() {
                PhiScreeningDecision::Safe
            } else {
                PhiScreeningDecision::Review
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::TextBox;

    fn detection(confidences: &[f32]) -> DetectionResult {
        DetectionResult {
            has_text: !confidences.is_empty(),
            boxes: confidences
                .iter()
                .map(|&c| TextBox {
                    points: [(0.0, 0.0); 4],
                    confidence: c,
                })
                .collect(),
            image_width: 100,
            image_height: 100,
        }
    }

    #[test]
    fn burned_in_yes_is_unsafe() {
        let m = MetadataFlags {
            burned_in_annotation: Some(true),
            ..Default::default()
        };
        assert_eq!(
            decide(&ScreeningConfig::default(), &m, None),
            PhiScreeningDecision::Unsafe
        );
    }

    #[test]
    fn strong_detected_text_is_unsafe() {
        let m = MetadataFlags::default();
        let d = detection(&[0.9]);
        assert_eq!(
            decide(&ScreeningConfig::default(), &m, Some(&d)),
            PhiScreeningDecision::Unsafe
        );
    }

    #[test]
    fn clean_metadata_and_no_text_is_safe() {
        let m = MetadataFlags {
            burned_in_annotation: Some(false),
            modality: Some("MR".into()),
            ..Default::default()
        };
        let d = detection(&[]);
        assert_eq!(
            decide(&ScreeningConfig::default(), &m, Some(&d)),
            PhiScreeningDecision::Safe
        );
    }

    #[test]
    fn high_risk_modality_without_text_is_review() {
        let m = MetadataFlags {
            burned_in_annotation: Some(false),
            modality: Some("US".into()),
            ..Default::default()
        };
        let d = detection(&[]);
        // high-risk overrides the explicit NO -> Review
        assert_eq!(
            decide(&ScreeningConfig::default(), &m, Some(&d)),
            PhiScreeningDecision::Review
        );
    }

    #[test]
    fn no_detector_and_no_metadata_is_review() {
        assert_eq!(
            decide(&ScreeningConfig::default(), &MetadataFlags::default(), None),
            PhiScreeningDecision::Review
        );
    }
}
