//! The versions of the Z-machine.

/// A version of the Z-machine.
///
/// Versions differ in how big a story file can be, how addresses are
/// packed, which instructions exist, and how many objects and properties
/// there can be. Anything that depends on those differences asks the
/// version instead of assuming one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ZVersion {
    #[default]
    V3,
    V4,
    V5,
    V6,
    V7,
    V8,
}

impl ZVersion {
    /// The version with this number, if there is one.
    pub fn from_number(number: i32) -> Option<Self> {
        match number {
            3 => Some(Self::V3),
            4 => Some(Self::V4),
            5 => Some(Self::V5),
            6 => Some(Self::V6),
            7 => Some(Self::V7),
            8 => Some(Self::V8),
            _ => None,
        }
    }

    /// The version that goes by this name. These are the names of Infocom's
    /// interpreters, which is how their source says what it's for.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "ZIP" => Some(Self::V3),
            "EZIP" => Some(Self::V4),
            "XZIP" => Some(Self::V5),
            "YZIP" => Some(Self::V6),
            _ => None,
        }
    }

    /// The version as the number that goes in a story file's first byte.
    pub fn number(self) -> u8 {
        match self {
            Self::V3 => 3,
            Self::V4 => 4,
            Self::V5 => 5,
            Self::V6 => 6,
            Self::V7 => 7,
            Self::V8 => 8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_versions_go_both_ways() {
        for number in 3..=8 {
            let version = ZVersion::from_number(number).unwrap();
            assert_eq!(i32::from(version.number()), number);
        }
        assert_eq!(ZVersion::from_number(2), None);
        assert_eq!(ZVersion::from_number(9), None);
    }

    #[test]
    fn infocoms_names_map_to_versions() {
        assert_eq!(ZVersion::from_name("ZIP"), Some(ZVersion::V3));
        assert_eq!(ZVersion::from_name("EZIP"), Some(ZVersion::V4));
        assert_eq!(ZVersion::from_name("XZIP"), Some(ZVersion::V5));
        assert_eq!(ZVersion::from_name("YZIP"), Some(ZVersion::V6));
        assert_eq!(ZVersion::from_name("GLULX"), None);
    }
}
