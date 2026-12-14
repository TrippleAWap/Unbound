//! Unity engine version strings such as `"2022.3.22f1"`.

use std::fmt;

/// A parsed Unity engine version. Only the numeric triple matters for format decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct UnityVersion {
    /// Major (year) component, e.g. `2022`.
    pub major: u32,
    /// Minor component, e.g. `3`.
    pub minor: u32,
    /// Patch component, e.g. `22`.
    pub patch: u32,
}

impl UnityVersion {
    /// Builds a version from its parts.
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Parses `"2022.3.22f1"`, `"5.x.x"`-style strings. Returns `None` for stripped (`"0.0.0"`)
    /// or non-numeric versions.
    pub fn parse(s: &str) -> Option<Self> {
        let mut parts = s.split('.');
        let major = leading_number(parts.next()?)?;
        let minor = leading_number(parts.next()?)?;
        let patch = parts.next().and_then(leading_number).unwrap_or(0);
        if major == 0 {
            return None;
        }
        Some(Self::new(major, minor, patch))
    }

    /// Whether this engine uses the new `ArchiveFlags` meaning, where `0x200` is
    /// `BlockInfoNeedPaddingAtStart` (spec §2.2: 2020.3.34 / 2021.3.2 / 2022.1.1 and newer).
    pub fn uses_new_archive_flags(&self) -> bool {
        let v = (self.major, self.minor, self.patch);
        match self.major {
            0..=2019 => false,
            2020 => v >= (2020, 3, 34),
            2021 => v >= (2021, 3, 2),
            2022 => v >= (2022, 1, 1),
            _ => true,
        }
    }
}

fn leading_number(s: &str) -> Option<u32> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    s[..end].parse().ok()
}

impl fmt::Display for UnityVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_versions() {
        assert_eq!(
            UnityVersion::parse("2022.3.22f1"),
            Some(UnityVersion::new(2022, 3, 22))
        );
        assert_eq!(UnityVersion::parse("5.x.x"), None);
        assert_eq!(UnityVersion::parse("0.0.0"), None);
        assert_eq!(
            UnityVersion::parse("2019.4"),
            Some(UnityVersion::new(2019, 4, 0))
        );
    }

    #[test]
    fn archive_flag_gate() {
        // spec §2.2 version gate.
        assert!(UnityVersion::new(2022, 3, 22).uses_new_archive_flags());
        assert!(UnityVersion::new(2022, 1, 1).uses_new_archive_flags());
        assert!(!UnityVersion::new(2022, 1, 0).uses_new_archive_flags());
        assert!(UnityVersion::new(2021, 3, 2).uses_new_archive_flags());
        assert!(!UnityVersion::new(2021, 3, 1).uses_new_archive_flags());
        assert!(UnityVersion::new(2020, 3, 34).uses_new_archive_flags());
        assert!(!UnityVersion::new(2020, 3, 33).uses_new_archive_flags());
        assert!(!UnityVersion::new(2019, 4, 40).uses_new_archive_flags());
        assert!(UnityVersion::new(2023, 1, 0).uses_new_archive_flags());
    }
}
