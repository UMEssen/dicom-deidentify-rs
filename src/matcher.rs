use crate::error::{DeidentifyError, Result};
use dicom_core::Tag;

/// Combine a [`Tag`] into the single 32-bit value `(group << 16) | element`,
/// matching how the profile-table patterns are compared.
#[inline]
pub(crate) fn combined(tag: Tag) -> u32 {
    ((tag.group() as u32) << 16) | (tag.element() as u32)
}

/// Decides whether a profile-table entry applies to a given tag.
///
/// Mirrors the three `Deidentifier` subclasses of the Scala implementation:
/// an exact tag, a wildcard range (`x` placeholders, e.g. `(50xx,xxxx)`), or the
/// "odd private group" rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matcher {
    Exact(u32),
    Range { from: u32, to: u32 },
    OddGroup,
}

impl Matcher {
    /// Parse a profile-table `Tag` string such as `"(0008,0050)"`, `"(50xx,xxxx)"`
    /// or one containing `"odd"`.
    pub fn parse(pattern: &str) -> Result<Matcher> {
        if pattern.contains("odd") {
            return Ok(Matcher::OddGroup);
        }

        let (group, element) = split_tag(pattern)
            .ok_or_else(|| DeidentifyError::BadTagPattern(pattern.to_string()))?;

        if pattern.contains('x') || pattern.contains('X') {
            let from = hex_combined(group, element, '0')?;
            let to = hex_combined(group, element, 'F')?;
            Ok(Matcher::Range { from, to })
        } else {
            Ok(Matcher::Exact(hex_combined(group, element, '0')?))
        }
    }

    pub fn matches(&self, tag: Tag) -> bool {
        let value = combined(tag);
        match *self {
            Matcher::Exact(t) => value == t,
            Matcher::Range { from, to } => value >= from && value <= to,
            // private (odd-numbered group) attributes
            Matcher::OddGroup => (tag.group() & 1) == 1,
        }
    }
}

/// Extract the 4-char group and element substrings from `"( gggg , eeee )"`.
fn split_tag(pattern: &str) -> Option<(&str, &str)> {
    let inner = pattern.trim().strip_prefix('(')?.strip_suffix(')')?;
    let (g, e) = inner.split_once(',')?;
    let (g, e) = (g.trim(), e.trim());
    if g.len() == 4 && e.len() == 4 {
        Some((g, e))
    } else {
        None
    }
}

/// Combine a group/element pair into a u32, replacing wildcard `x` with `fill`.
fn hex_combined(group: &str, element: &str, fill: char) -> Result<u32> {
    let normalize = |s: &str| -> String {
        s.chars()
            .map(|c| if c == 'x' || c == 'X' { fill } else { c })
            .collect()
    };
    let s = format!("{}{}", normalize(group), normalize(element));
    u32::from_str_radix(&s, 16)
        .map_err(|_| DeidentifyError::BadTagPattern(format!("({group},{element})")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_exact_tag() {
        let m = Matcher::parse("(0008,0050)").unwrap();
        assert_eq!(m, Matcher::Exact(0x0008_0050));
        assert!(m.matches(Tag(0x0008, 0x0050)));
        assert!(!m.matches(Tag(0x0008, 0x0051)));
    }

    #[test]
    fn parses_wildcard_range() {
        let m = Matcher::parse("(50xx,xxxx)").unwrap();
        assert_eq!(
            m,
            Matcher::Range {
                from: 0x5000_0000,
                to: 0x50FF_FFFF
            }
        );
        assert!(m.matches(Tag(0x5012, 0x3456)));
        assert!(!m.matches(Tag(0x5100, 0x0000)));
    }

    #[test]
    fn odd_group_matches_private_groups() {
        let m = Matcher::parse("anything containing odd").unwrap();
        assert_eq!(m, Matcher::OddGroup);
        assert!(m.matches(Tag(0x0009, 0x0010))); // odd group
        assert!(!m.matches(Tag(0x0008, 0x0010))); // even group
    }

    #[test]
    fn tolerates_internal_whitespace() {
        let m = Matcher::parse("( 0010 , 0010 )").unwrap();
        assert_eq!(m, Matcher::Exact(0x0010_0010));
    }
}
