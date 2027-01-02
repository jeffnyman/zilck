//! Tests that run the `zilck` binary the way a person would.

use std::path::PathBuf;
use std::process::{Command, Output};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/eval")
        .join(name)
}

fn zilck(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_zilck"))
        .args(args)
        .output()
        .expect("the zilck binary should run")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

#[test]
fn eval_runs_a_file_and_the_file_it_inserts() {
    let main = fixture("main.zil");
    let output = zilck(&["eval", main.to_str().unwrap()]);

    assert!(output.status.success(), "{}", text(&output.stderr));
    // Adding up to 2000 recurses 2000 calls deep, which only works because
    // the evaluator runs on a thread with a big stack.
    assert_eq!(
        text(&output.stdout),
        "3 squared is 9\nThe numbers up to 2000 add up to 2001000\n"
    );
    assert_eq!(text(&output.stderr), "");
}

#[test]
fn eval_reports_errors_with_their_place_and_carries_on() {
    let broken = fixture("broken.zil");
    let output = zilck(&["eval", broken.to_str().unwrap()]);

    assert!(!output.status.success());
    assert_eq!(text(&output.stdout), "before and after\n");

    let errors = text(&output.stderr);
    assert!(errors.contains("broken.zil:4:8: "), "{errors}");
    assert!(errors.contains("NO-SUCH-THING"), "{errors}");
    assert!(errors.ends_with("1 error\n"), "{errors}");
}

#[test]
fn eval_says_so_when_the_file_isnt_there() {
    let missing = fixture("no-such-file.zil");
    let output = zilck(&["eval", missing.to_str().unwrap()]);

    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("there's no file named no-such-file.zil"));
}

#[test]
fn eval_wants_exactly_one_file() {
    assert!(!zilck(&["eval"]).status.success());
    assert!(!zilck(&["eval", "a.zil", "b.zil"]).status.success());
}
