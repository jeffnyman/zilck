//! Loading source files.
//!
//! A file is read one object at a time, and each object is evaluated before
//! the next is read. That order matters: evaluating one object can change
//! what the next one means, and `INSERT-FILE` loads a whole other file in
//! the middle of this one.
//!
//! An error doesn't stop a load. It's set aside and the load carries on
//! with the next object, so one run can report everything that's wrong.

use super::error::{ErrorKind, MdlError};
use super::value::Value;
use super::{EvalResult, Interp};
use crate::files::Loaded;
use crate::reader::Reader;
use crate::source::{SourceFile, SourceMap};

impl Interp {
    /// Reads a file and evaluates everything in it.
    ///
    /// The name is looked up relative to wherever this evaluator's files
    /// come from. A name with no extension is tried as `.zil` and then as
    /// `.mud` before it's tried as given.
    ///
    /// This fails only if the file can't be had at all. What goes wrong
    /// inside the file is added to [`Interp::errors`] instead, and the rest
    /// of the file is still evaluated.
    pub fn load(&mut self, name: &str) -> Result<(), MdlError> {
        let Loaded { name, text } = self.find_file(name)?;
        let file = self.sources.add(name.clone(), text).map_err(|error| {
            let message = error.to_string();
            self.error(ErrorKind::FileUnreadable { name, message })
        })?;
        let Some(text) = self.sources.get(file).map(SourceFile::shared_text) else {
            return Ok(());
        };

        // Whatever led here, what's read from now on is in a source file.
        let was_detached = std::mem::replace(&mut self.detached, false);
        for object in Reader::new(file, &text) {
            let outcome = match object {
                Ok(node) => self.eval_node(&node).map(drop),
                Err(error) => Err(MdlError {
                    kind: ErrorKind::Syntax {
                        message: error.to_string(),
                    },
                    span: Some(error.span()),
                }),
            };
            if let Err(error) = outcome {
                self.errors.push(error);
            }
        }
        self.detached = was_detached;
        Ok(())
    }

    fn find_file(&self, name: &str) -> Result<Loaded, MdlError> {
        let has_extension = name
            .rsplit(['/', '\\'])
            .next()
            .is_some_and(|last| last.contains('.'));
        let mut candidates = Vec::new();
        if !has_extension {
            candidates.push(format!("{name}.zil"));
            candidates.push(format!("{name}.mud"));
        }
        candidates.push(name.to_owned());

        for candidate in candidates {
            match self.files.read(&candidate) {
                Ok(loaded) => return Ok(loaded),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(self.error(ErrorKind::FileUnreadable {
                        name: candidate,
                        message: error.to_string(),
                    }));
                }
            }
        }
        let name = name.to_owned();
        Err(self.error(ErrorKind::FileNotFound { name }))
    }

    /// What went wrong in the files loaded so far, in the order it
    /// happened.
    pub fn errors(&self) -> &[MdlError] {
        &self.errors
    }

    /// Hands over the errors collected so far and starts a fresh list.
    pub fn take_errors(&mut self) -> Vec<MdlError> {
        std::mem::take(&mut self.errors)
    }

    /// The text of every file loaded so far, which is what the spans in
    /// errors and values point into.
    pub fn sources(&self) -> &SourceMap {
        &self.sources
    }

    /// An error as one line for a person: where it happened, if that's
    /// known, and then what it was.
    pub fn describe(&self, error: &MdlError) -> String {
        let place = error.span.and_then(|span| {
            let file = self.sources.get(span.file)?;
            let at = file.line_col(span.start);
            Some(format!("{}:{}:{}", file.name(), at.line, at.column))
        });
        match place {
            Some(place) => format!("{place}: {error}"),
            None => error.to_string(),
        }
    }
}

/// `<INSERT-FILE name>` loads a file right here, in the middle of whatever
/// is being loaded. `FLOAD` is the same thing. Anything after the name is
/// ignored, which is what ZILF does with the `T` that Infocom's source puts
/// there.
pub(super) fn insert_file(interp: &mut Interp, args: &[Value]) -> EvalResult {
    if args.is_empty() {
        return Err(interp.wrong_count("at least 1 argument", 0).into());
    }
    let Some(name) = args[0].as_string() else {
        return Err(interp.wrong_type(args, 0, "a STRING").into());
    };
    interp.load(&name.text())?;
    Ok(Value::string("DONE"))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io;
    use std::rc::Rc;

    use super::super::{ErrorKind, Interp};
    use crate::files::{FileAccess, Loaded, MemoryFiles};

    /// Somewhere for output to go that a test can look at afterward.
    #[derive(Clone, Default)]
    struct Captured(Rc<RefCell<Vec<u8>>>);

    impl io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Captured {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.borrow()).into_owned()
        }
    }

    /// Loads `main.zil` from these files and returns the evaluator and
    /// everything it printed.
    fn load(files: &[(&str, &str)]) -> (Interp, String) {
        let mut memory = MemoryFiles::new();
        for (name, text) in files {
            memory.add(*name, *text);
        }
        let mut interp = Interp::with_files(memory);
        let captured = Captured::default();
        interp.set_output(Box::new(captured.clone()));
        interp
            .load("main.zil")
            .expect("expected main.zil to be found");
        (interp, captured.text())
    }

    fn kinds(interp: &Interp) -> Vec<ErrorKind> {
        interp
            .errors()
            .iter()
            .map(|error| error.kind.clone())
            .collect()
    }

    #[test]
    fn a_file_is_evaluated_from_top_to_bottom() {
        let (interp, output) = load(&[("main.zil", "<SETG X 2> <PRINC <* ,X 21>>")]);
        assert_eq!(output, "42");
        assert!(interp.errors().is_empty());
    }

    #[test]
    fn each_object_is_evaluated_before_the_next_is_read() {
        // The `%` form is evaluated while the second object is being read,
        // so it only works if the first has already been evaluated.
        let (interp, output) = load(&[("main.zil", "<SETG X 5> <PRINC %,X>")]);
        assert_eq!(output, "5");
        assert!(interp.errors().is_empty());
    }

    #[test]
    fn insert_file_loads_another_file_in_the_middle_of_this_one() {
        let (interp, output) = load(&[
            (
                "main.zil",
                "<PRINC \"before \"> <INSERT-FILE \"other.zil\"> <PRINC ,FROM-OTHER>",
            ),
            (
                "other.zil",
                "<PRINC \"during \"> <SETG FROM-OTHER \"after\">",
            ),
        ]);
        assert_eq!(output, "before during after");
        assert!(interp.errors().is_empty());
    }

    #[test]
    fn insert_file_returns_done_and_ignores_extra_arguments() {
        let (_, output) = load(&[
            ("main.zil", "<PRIN1 <INSERT-FILE \"other\" T 3>>"),
            ("other.zil", "1"),
        ]);
        assert_eq!(output, "\"DONE\"");
    }

    #[test]
    fn fload_is_another_name_for_insert_file() {
        let (_, output) = load(&[
            ("main.zil", "<PRIN1 <FLOAD \"other\">>"),
            ("other.zil", "<PRINC \"hi \">"),
        ]);
        assert_eq!(output, "hi \"DONE\"");
    }

    #[test]
    fn a_name_without_an_extension_is_tried_as_zil_and_then_mud() {
        let (interp, output) = load(&[
            ("main.zil", "<INSERT-FILE \"one\"> <INSERT-FILE \"two\">"),
            ("one.zil", "<PRINC \"zil \">"),
            ("one.mud", "<PRINC \"wrong \">"),
            ("two.mud", "<PRINC \"mud\">"),
        ]);
        assert_eq!(output, "zil mud");
        assert!(interp.errors().is_empty());
    }

    #[test]
    fn a_name_with_an_extension_is_taken_as_it_stands() {
        let (interp, _) = load(&[
            ("main.zil", "<INSERT-FILE \"one.txt\">"),
            ("one.txt.zil", "1"),
        ]);
        assert_eq!(
            kinds(&interp),
            [ErrorKind::FileNotFound {
                name: "one.txt".into()
            }]
        );
    }

    #[test]
    fn file_names_match_in_any_case() {
        // Infocom's source asks for "GMACROS" and means gmacros.zil.
        let (interp, output) = load(&[
            ("main.zil", "<INSERT-FILE \"GMACROS\" T>"),
            ("gmacros.zil", "<PRINC \"found\">"),
        ]);
        assert_eq!(output, "found");
        assert!(interp.errors().is_empty());
    }

    #[test]
    fn files_can_be_nested() {
        let (interp, output) = load(&[
            ("main.zil", "<INSERT-FILE \"a\"> <PRINC \"main\">"),
            ("a.zil", "<INSERT-FILE \"b\"> <PRINC \"a \">"),
            ("b.zil", "<PRINC \"b \">"),
        ]);
        assert_eq!(output, "b a main");
        assert_eq!(interp.sources().len(), 3);
    }

    #[test]
    fn a_missing_file_is_an_error_where_it_was_asked_for() {
        let (interp, output) = load(&[("main.zil", "<INSERT-FILE \"nope\"> <PRINC \"on\">")]);
        assert_eq!(output, "on");
        assert_eq!(
            kinds(&interp),
            [ErrorKind::FileNotFound {
                name: "nope".into()
            }]
        );
        assert_eq!(
            interp.describe(&interp.errors()[0]),
            "main.zil:1:1: there's no file named nope"
        );
    }

    #[test]
    fn a_missing_main_file_is_the_one_failure_load_reports_directly() {
        let mut interp = Interp::new();
        let error = interp.load("main.zil").unwrap_err();
        assert_eq!(
            error.kind,
            ErrorKind::FileNotFound {
                name: "main.zil".into()
            }
        );
        assert!(interp.errors().is_empty());
    }

    #[test]
    fn a_file_that_cant_be_read_says_why() {
        struct Broken;
        impl FileAccess for Broken {
            fn read(&self, _: &str) -> io::Result<Loaded> {
                Err(io::Error::other("the disk is on fire"))
            }
        }

        let error = Interp::with_files(Broken).load("main.zil").unwrap_err();
        assert_eq!(
            error.kind,
            ErrorKind::FileUnreadable {
                name: "main.zil".into(),
                message: "the disk is on fire".into()
            }
        );
    }

    #[test]
    fn an_error_doesnt_stop_the_rest_of_the_file() {
        // ZILF carries on the same way.
        let (interp, output) = load(&[(
            "main.zil",
            "<PRINC \"one \">\n<+ 1 <NOSUCH>>\n<PRINC \"two\">",
        )]);
        assert_eq!(output, "one two");
        assert_eq!(
            kinds(&interp),
            [ErrorKind::UnassignedCall {
                name: "NOSUCH".into()
            }]
        );
    }

    #[test]
    fn an_error_in_an_inserted_file_doesnt_stop_either_file() {
        let (interp, output) = load(&[
            ("main.zil", "<PRIN1 <INSERT-FILE \"other\">>"),
            ("other.zil", "<NOSUCH>\n<PRINC \"still here \">"),
        ]);
        assert_eq!(output, "still here \"DONE\"");
        assert_eq!(
            interp.describe(&interp.errors()[0]),
            "other.zil:1:1: `NOSUCH` can't be called because nothing is assigned to it"
        );
    }

    #[test]
    fn a_syntax_error_is_reported_and_reading_carries_on() {
        // ZILF gives up on a file at the first syntax error. The reader
        // here can find where the broken object ends, so it keeps going.
        let (interp, output) = load(&[(
            "main.zil",
            "<PRINC \"one \">\n<PRINC \"x\"]\n<PRINC \"two\">",
        )]);
        assert_eq!(output, "one two");
        assert!(matches!(
            kinds(&interp).as_slice(),
            [ErrorKind::Syntax { .. }]
        ));
        assert!(
            interp
                .describe(&interp.errors()[0])
                .starts_with("main.zil:2:")
        );
    }

    #[test]
    fn errors_come_out_in_the_order_they_happened() {
        let (mut interp, _) = load(&[
            ("main.zil", "<ONE>\n<INSERT-FILE \"other\">\n<THREE>"),
            ("other.zil", "<TWO>"),
        ]);
        let names: Vec<_> = interp
            .take_errors()
            .into_iter()
            .map(|error| error.kind.to_string())
            .collect();
        assert_eq!(names.len(), 3);
        assert!(names[0].contains("ONE"));
        assert!(names[1].contains("TWO"));
        assert!(names[2].contains("THREE"));
        assert!(interp.errors().is_empty());
    }

    #[test]
    fn a_file_that_inserts_itself_runs_out_of_room_and_not_out_of_stack() {
        let mut interp =
            Interp::with_files(MemoryFiles::new().with("main.zil", "<INSERT-FILE \"main\">"));
        interp.set_stack_budget(256 * 1024);
        interp.load("main.zil").unwrap();
        assert!(kinds(&interp).contains(&ErrorKind::TooDeep));
    }

    #[test]
    fn insert_file_checks_what_its_given() {
        let (interp, _) = load(&[("main.zil", "<INSERT-FILE>\n<INSERT-FILE 5>")]);
        assert!(matches!(
            kinds(&interp).as_slice(),
            [
                ErrorKind::WrongArgCount {
                    builtin: "INSERT-FILE",
                    ..
                },
                ErrorKind::WrongType {
                    builtin: "INSERT-FILE",
                    index: 1,
                    ..
                }
            ]
        ));
    }

    #[test]
    fn printing_comes_in_the_flavors_zilf_has() {
        let (_, output) = load(&[(
            "main.zil",
            "<PRINC \"a\"> <PRIN1 \"b\"> <PRINC !\\c> <PRIN1 !\\d> <PRINC '(1 \"two\" !\\3)>",
        )]);
        assert_eq!(output, "a\"b\"c!\\d(1 two 3)");
    }

    #[test]
    fn crlf_ends_the_line_and_print_puts_the_value_on_its_own() {
        let (_, output) = load(&[("main.zil", "<PRINC 1> <CRLF> <PRINT \"x\"> <PRINC 2>")]);
        assert_eq!(output, "1\n\n\"x\" 2");
    }

    #[test]
    fn printing_returns_what_was_printed_and_crlf_returns_true() {
        let (_, output) = load(&[(
            "main.zil",
            "<PRIN1 <PRINC \"x\">> <PRIN1 <PRIN1 5>> <PRIN1 <CRLF>>",
        )]);
        assert_eq!(output, "x\"x\"55\nT");
    }

    #[test]
    fn printing_takes_one_value_and_maybe_a_channel() {
        let (interp, output) = load(&[("main.zil", "<PRINC>\n<PRINC 1 2>\n<PRINC 1 2 3>")]);
        assert_eq!(output, "1");
        assert_eq!(interp.errors().len(), 2);
    }
}
