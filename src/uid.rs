//! UID replacement for the `U` action.
//!
//! `dicom-rs` ships no UID generator (unlike dcm4che's `UIDUtils`), so we derive a
//! deterministic, name-based UID from the source value. Determinism is what makes the
//! result "internally consistent within a set of instances": the same source UID always
//! maps to the same replacement, so cross-references (e.g. `ReferencedSOPInstanceUID`)
//! stay intact across every instance in a study/series.

use sha2::{Digest, Sha256};
use std::collections::HashMap;

/// The DICOM-registered root for UUID-derived OIDs (PS3.5 B.2). Default replacement root.
pub const UUID_ROOT: &str = "2.25";

/// Deterministically derive a UID from `source` under the given OID `root`.
///
/// Hashes the source with SHA-256, folds the first 128 bits into a decimal integer and
/// appends it to `root`. Stable across processes and machines, and ≤ 64 chars (the UI
/// VR limit) for the default root.
pub fn name_based_uid(source: &str, root: &str) -> String {
    let digest = Sha256::digest(source.as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    let n = u128::from_be_bytes(bytes);
    format!("{root}.{n}")
}

/// Type of the pluggable replacement strategy.
type Strategy = Box<dyn FnMut(&str) -> String + Send>;

/// Maps source UIDs to replacement UIDs, caching each mapping so repeated and
/// cross-referencing occurrences resolve consistently. Reuse one mapper across all
/// instances you de-identify together to preserve references between them.
pub struct UidMapper {
    cache: HashMap<String, String>,
    strategy: Strategy,
}

impl UidMapper {
    /// Mapper using the deterministic [`name_based_uid`] strategy under [`UUID_ROOT`].
    pub fn new() -> Self {
        Self::with_root(UUID_ROOT)
    }

    /// Deterministic mapper emitting UIDs under a custom OID `root` (e.g. your org root).
    pub fn with_root(root: &str) -> Self {
        let root = root.to_string();
        Self {
            cache: HashMap::new(),
            strategy: Box::new(move |src| name_based_uid(src, &root)),
        }
    }

    /// Mapper with a fully custom replacement strategy. Results are still cached, so the
    /// strategy is invoked at most once per distinct source UID.
    pub fn with_strategy(strategy: impl FnMut(&str) -> String + Send + 'static) -> Self {
        Self {
            cache: HashMap::new(),
            strategy: Box::new(strategy),
        }
    }

    /// Replacement UID for `source`, computing and caching it on first sight.
    pub fn map(&mut self, source: &str) -> String {
        if let Some(existing) = self.cache.get(source) {
            return existing.clone();
        }
        let mapped = (self.strategy)(source);
        self.cache.insert(source.to_string(), mapped.clone());
        mapped
    }
}

impl Default for UidMapper {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_based_uid_is_deterministic_and_bounded() {
        let a = name_based_uid("1.2.840.113619.2.55.3.1234", UUID_ROOT);
        let b = name_based_uid("1.2.840.113619.2.55.3.1234", UUID_ROOT);
        assert_eq!(a, b);
        assert!(a.starts_with("2.25."));
        assert!(a.len() <= 64, "UID must fit the UI VR (got {})", a.len());
    }

    #[test]
    fn distinct_sources_map_distinctly() {
        assert_ne!(
            name_based_uid("1.2.3", UUID_ROOT),
            name_based_uid("1.2.4", UUID_ROOT)
        );
    }

    #[test]
    fn mapper_is_consistent_across_calls() {
        let mut m = UidMapper::new();
        let first = m.map("1.2.3.4");
        let again = m.map("1.2.3.4");
        assert_eq!(first, again);
        assert_ne!(first, m.map("9.9.9.9"));
    }
}
