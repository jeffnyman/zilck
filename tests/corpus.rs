//! Tests that run against source kept outside the repository.
//!
//! The corpus lives in a resources directory next to the repository, or
//! wherever `ZILCK_RESOURCES` points. When it isn't there, these tests pass
//! without doing anything.

use std::path::PathBuf;

use zilck::files::DiskFiles;
use zilck::mdl::{ErrorKind, Interp};
use zilck::reader::Reader;
use zilck::source::SourceMap;

fn resources() -> Option<PathBuf> {
    let dir = std::env::var_os("ZILCK_RESOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../zilck-resources"));
    dir.is_dir().then_some(dir)
}

#[test]
fn zork1_source_reads_without_errors() {
    let Some(dir) = resources().map(|dir| dir.join("corpus/zork1-zil")) else {
        eprintln!("skipped: no resources directory");
        return;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        eprintln!("skipped: no Zork I source in the resources directory");
        return;
    };

    let mut map = SourceMap::new();
    let mut problems = Vec::new();
    let mut forms = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "zil") {
            continue;
        }
        let bytes = std::fs::read(&path).expect("the file should be readable");
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let file = map.add(name.clone(), text).expect("the file should fit");
        let source = map.get(file).unwrap();

        for result in Reader::new(file, source.text()) {
            match result {
                Ok(_) => forms += 1,
                Err(error) => {
                    let at = source.line_col(error.span().start);
                    problems.push(format!("{name}:{}:{}: {error}", at.line, at.column));
                }
            }
        }
    }

    assert!(problems.is_empty(), "read errors:\n{}", problems.join("\n"));
    assert!(forms > 0, "expected to find some source to read");
}

#[test]
fn zork1_main_file_pulls_in_every_file_it_inserts() {
    let Some(dir) = resources().map(|dir| dir.join("corpus/zork1-zil")) else {
        eprintln!("skipped: no resources directory");
        return;
    };
    if !dir.join("zork1.zil").is_file() {
        eprintln!("skipped: no Zork I source in the resources directory");
        return;
    }

    let mut interp = Interp::with_files(DiskFiles::new(&dir));
    interp.set_output(Box::new(std::io::sink()));
    interp
        .load("zork1.zil")
        .expect("the main file should be found");

    // The evaluator doesn't know ZIL's own forms yet, so there are plenty
    // of errors. What matters here is that none of them is about a file:
    // the main file and the nine it inserts all got found and read.
    let about_files: Vec<_> = interp
        .errors()
        .iter()
        .filter(|error| {
            matches!(
                error.kind,
                ErrorKind::FileNotFound { .. }
                    | ErrorKind::FileUnreadable { .. }
                    | ErrorKind::Syntax { .. }
            )
        })
        .map(|error| interp.describe(error))
        .collect();
    assert!(about_files.is_empty(), "{}", about_files.join("\n"));
    assert_eq!(interp.sources().len(), 10);
}

#[test]
fn zork1_defines_its_routines_globals_constants_and_tables() {
    let Some(dir) = resources().map(|dir| dir.join("corpus/zork1-zil")) else {
        eprintln!("skipped: no resources directory");
        return;
    };
    if !dir.join("zork1.zil").is_file() {
        eprintln!("skipped: no Zork I source in the resources directory");
        return;
    }

    let mut interp = Interp::with_files(DiskFiles::new(&dir));
    interp.set_output(Box::new(std::io::sink()));
    interp
        .load("zork1.zil")
        .expect("the main file should be found");

    // The only errors left should be forms that aren't defined yet.
    let unexpected: Vec<_> = interp
        .errors()
        .iter()
        .filter(|error| !matches!(error.kind, ErrorKind::UnassignedCall { .. }))
        .map(|error| interp.describe(error))
        .collect();
    assert!(unexpected.is_empty(), "{}", unexpected.join("\n"));

    let context = interp.context();
    assert_eq!(context.version(), zilck::zil::ZVersion::V3);
    assert_eq!(context.routines().count(), 441, "routines");
    assert_eq!(context.globals().count(), 151, "globals");
    assert_eq!(context.constants().count(), 101, "constants");
    assert_eq!(context.tables().count(), 186, "tables");
}
