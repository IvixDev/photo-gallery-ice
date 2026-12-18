//! Version numbers (1.2.3), to know whether a release is newer.
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// "1.2.3" or "v1.2.3"; anything else (a pre-release, say) is not a version we offer.
    pub fn parse(s: &str) -> Option<Version> {
        let mut n = s.strip_prefix('v').unwrap_or(s).split('.').map(|p| if p.bytes().all(|b| b.is_ascii_digit()) { p.parse::<u32>().ok() } else { None });
        let v = Version(n.next()??, n.next()??, n.next()??);
        n.next().is_none().then_some(v)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("v1.10.0") > v("1.9.9"));
        assert!(v("2.0.0") > v("1.99.99"));
        assert_eq!(v("v1.2.0").to_string(), "1.2.0");
        for bad in ["", "v", "1.2", "1.2.3.4", "1.2.3-beta", "1..3", "+1.2.3", "a.b.c"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }
}
