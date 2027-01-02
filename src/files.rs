//! Where source files come from.
//!
//! Nothing in the pipeline opens a file itself. It asks a [`FileAccess`] for
//! the file by name and gets text back. On a desktop that's the filesystem.
//! In a browser or an editor there may be no filesystem to ask, and the
//! files live in memory instead.

use std::io;
use std::path::{Path, PathBuf};

/// A source file that was found and read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    /// What to call the file when talking about it. This can differ from
    /// the name that was asked for, in the case of its letters for one.
    pub name: String,
    pub text: String,
}

/// Something that can produce the text of a source file.
pub trait FileAccess {
    /// Reads the file with this name.
    ///
    /// Names are matched without regard to case, because Infocom's source
    /// asks for `"GMACROS"` and the file on disk today is `gmacros.zil`. A
    /// file that isn't there is an error of kind [`io::ErrorKind::NotFound`].
    fn read(&self, name: &str) -> io::Result<Loaded>;
}

/// Source files in a directory on disk.
#[derive(Debug, Clone)]
pub struct DiskFiles {
    root: PathBuf,
}

impl DiskFiles {
    /// Files under `root`. Names are taken relative to it.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl FileAccess for DiskFiles {
    fn read(&self, name: &str) -> io::Result<Loaded> {
        let asked = self.root.join(name);
        let path = match name_on_disk(&asked) {
            Some(path) => path,
            None if asked.is_file() => asked,
            None => return Err(io::ErrorKind::NotFound.into()),
        };

        // Source this old isn't always valid UTF-8, and a stray byte in a
        // comment is no reason to refuse the file.
        let bytes = std::fs::read(&path)?;
        Ok(Loaded {
            name: path.to_string_lossy().into_owned(),
            text: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }
}

/// Finds the file a path means by looking through its directory, so the
/// answer has the name the way the disk spells it. A name that matches
/// exactly wins over one that differs in case.
fn name_on_disk(path: &Path) -> Option<PathBuf> {
    let wanted = path.file_name()?.to_str()?;
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };

    let mut close = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let candidate = entry.path();
        let Some(found) = candidate.file_name().and_then(|found| found.to_str()) else {
            continue;
        };
        if !found.eq_ignore_ascii_case(wanted) || !candidate.is_file() {
            continue;
        }
        if found == wanted {
            return Some(candidate);
        }
        close.get_or_insert(candidate);
    }
    close
}

/// Source files held in memory.
#[derive(Debug, Clone, Default)]
pub struct MemoryFiles {
    files: Vec<Loaded>,
}

impl MemoryFiles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a file, replacing any that has exactly the same name.
    pub fn add(&mut self, name: impl Into<String>, text: impl Into<String>) {
        let name = name.into();
        let text = text.into();
        match self.files.iter_mut().find(|file| file.name == name) {
            Some(file) => file.text = text,
            None => self.files.push(Loaded { name, text }),
        }
    }

    /// The same files with one more, for building a set in one expression.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, text: impl Into<String>) -> Self {
        self.add(name, text);
        self
    }
}

impl FileAccess for MemoryFiles {
    fn read(&self, name: &str) -> io::Result<Loaded> {
        self.files
            .iter()
            .find(|file| file.name == name)
            .or_else(|| {
                self.files
                    .iter()
                    .find(|file| file.name.eq_ignore_ascii_case(name))
            })
            .cloned()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_files_give_back_what_was_added() {
        let files = MemoryFiles::new().with("main.zil", "<MAIN>");
        let loaded = files.read("main.zil").unwrap();
        assert_eq!(loaded.name, "main.zil");
        assert_eq!(loaded.text, "<MAIN>");
    }

    #[test]
    fn adding_a_file_again_replaces_it() {
        let files = MemoryFiles::new()
            .with("main.zil", "<OLD>")
            .with("main.zil", "<NEW>");
        assert_eq!(files.read("main.zil").unwrap().text, "<NEW>");
    }

    #[test]
    fn memory_files_match_names_in_any_case() {
        let files = MemoryFiles::new().with("gmacros.zil", "<MACROS>");
        let loaded = files.read("GMACROS.ZIL").unwrap();
        assert_eq!(loaded.name, "gmacros.zil");
    }

    #[test]
    fn an_exact_match_wins_over_one_in_another_case() {
        let files = MemoryFiles::new()
            .with("a.zil", "<LOWER>")
            .with("A.zil", "<UPPER>");
        assert_eq!(files.read("A.zil").unwrap().text, "<UPPER>");
    }

    #[test]
    fn a_missing_file_is_not_found() {
        let error = MemoryFiles::new().read("nope.zil").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);

        let error = DiskFiles::new(env!("CARGO_MANIFEST_DIR"))
            .read("no-such-file.zil")
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn disk_files_are_read_relative_to_the_root() {
        let files = DiskFiles::new(env!("CARGO_MANIFEST_DIR"));
        let loaded = files.read("Cargo.toml").unwrap();
        assert!(loaded.text.contains("zilck"));
        assert!(loaded.name.ends_with("Cargo.toml"));
    }

    #[test]
    fn disk_files_match_names_in_any_case() {
        let files = DiskFiles::new(env!("CARGO_MANIFEST_DIR"));
        let loaded = files.read("CARGO.TOML").unwrap();
        assert!(loaded.name.ends_with("Cargo.toml"));
    }

    #[test]
    fn a_directory_is_not_a_file() {
        let error = DiskFiles::new(env!("CARGO_MANIFEST_DIR"))
            .read("src")
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
