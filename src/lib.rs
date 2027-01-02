//! ZILCK, the ZIL Compilation Kit.
//!
//! This crate is the library half of the toolchain. The `zilck` binary is a
//! thin wrapper around it, and so is anything else that wants to compile ZIL
//! without shelling out.

pub mod files;
pub mod mdl;
pub mod reader;
pub mod source;
pub mod zil;

/// The version of the toolchain, taken from the crate manifest.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_the_manifest() {
        assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
        assert!(!VERSION.is_empty());
    }
}
