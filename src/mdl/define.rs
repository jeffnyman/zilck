//! The forms that define what a ZIL program is made of.
//!
//! Each of these adds something to the evaluator's
//! [`Context`](crate::zil::Context) and does very little else. They check
//! that a definition has the right shape, and leave what it means to the
//! stages that come after.

use super::atom::{AtomId, known};
use super::error::{ErrorKind, MdlError};
use super::function::Params;
use super::value::{Data, List, Value};
use super::{EvalResult, Interp};
use crate::zil::{Constant, Global, Routine, Table, TableFlags, Width, ZVersion};

impl Interp {
    /// Whether definitions are allowed to replace earlier ones right now.
    /// A program says so by giving `REDEFINE` a true local value, which
    /// Infocom's source does at the top with `<SET REDEFINE T>`.
    pub(super) fn redefining(&self) -> bool {
        self.local(known::REDEFINE)
            .is_some_and(|value| value.is_true())
    }

    /// Refuses a name that's already a routine, global, or constant,
    /// unless redefining is allowed.
    fn check_undefined(&self, name: AtomId) -> Result<(), MdlError> {
        if self.context.definition(name).is_some() && !self.redefining() {
            let name = self.atoms.name(name).to_owned();
            return Err(self.error(ErrorKind::AlreadyDefined { name }));
        }
        Ok(())
    }
}

/// `<VERSION which>` says which version of the Z-machine the program is
/// for: `ZIP`, `EZIP`, `XZIP`, `YZIP`, or a number from 3 to 8. In version
/// 3, a second argument of `TIME` asks for a status line that shows the
/// time.
pub(super) fn version(interp: &mut Interp, args: &[Value]) -> EvalResult {
    if args.is_empty() || args.len() > 2 {
        return Err(interp.wrong_count("1 or 2 arguments", args.len()).into());
    }

    let version = match args[0].data() {
        Data::Fix(number) if args[0].ty() == known::FIX => ZVersion::from_number(*number),
        Data::Atom(atom) if args[0].ty() == known::ATOM => {
            ZVersion::from_name(interp.atoms.name(*atom))
        }
        _ => return Err(interp.wrong_type(args, 0, "an ATOM or a FIX").into()),
    };
    let Some(version) = version else {
        let found = interp.display(&args[0]).to_string();
        return Err(interp.error(ErrorKind::UnknownVersion { found }).into());
    };

    let time = match args.get(1).map(Value::as_atom) {
        None => false,
        Some(Some(atom)) if interp.atoms.name(atom) == "TIME" => {
            if version != ZVersion::V3 {
                return Err(interp.error(ErrorKind::TimeNeedsVersion3).into());
            }
            true
        }
        Some(_) => return Err(interp.wrong_type(args, 1, "the atom TIME").into()),
    };

    interp.context.set_version(version, time);
    Ok(Value::fix(i32::from(version.number())))
}

/// `<CONSTANT name value>` names a value that never changes. The name also
/// gets the value as its global value, so the rest of the source can use it
/// while it's being evaluated.
pub(super) fn constant(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    let name = interp.atom_arg(args, 0)?;
    let value = args[1].clone();

    // Saying the same thing twice is fine. Infocom's source does it.
    let repeated = interp
        .context
        .constant(name)
        .is_some_and(|existing| existing.value.is_equal(&value));
    if !repeated {
        interp.check_undefined(name)?;
        interp.context.define_constant(Constant {
            name,
            value: value.clone(),
            span: interp.span,
        });
    }
    interp.set_global(name, value.clone());

    let described = List::from_values(vec![args[0].clone(), value]);
    Ok(Value::list(described).with_type(known::CONSTANT))
}

/// `<GLOBAL name value>` defines a variable that exists while the game
/// runs, and says what it starts out as. Unlike a constant, it gets no
/// global value here: it doesn't exist until the game is running.
///
/// There can be a third and fourth argument, a declaration and a size.
/// Nothing uses them yet.
pub(super) fn global(interp: &mut Interp, args: &[Value]) -> EvalResult {
    if args.len() < 2 || args.len() > 4 {
        return Err(interp.wrong_count("2 to 4 arguments", args.len()).into());
    }
    let name = interp.atom_arg(args, 0)?;
    let value = args[1].clone();

    interp.check_undefined(name)?;
    interp.context.define_global(Global {
        name,
        value: value.clone(),
        span: interp.span,
    });

    let described = List::from_values(vec![args[0].clone(), value]);
    Ok(Value::list(described).with_type(known::GLOBAL))
}

/// `<ROUTINE name (params) body...>` defines a routine. The body is kept
/// as written: it's code for the game, not for the evaluator, so nothing in
/// it is evaluated and its macros aren't expanded yet.
pub(super) fn routine(interp: &mut Interp, args: &List) -> EvalResult {
    let expected = "a name, a parameter list, and at least 1 expression";
    let mut cells = args.cells();
    let Some((first, span)) = cells.next() else {
        return Err(interp.wrong_count(expected, 0).into());
    };
    let Some(name) = first.as_atom() else {
        let kind = ErrorKind::WrongType {
            builtin: "ROUTINE",
            index: 1,
            expected: "an ATOM",
            found: interp.type_name(&first),
        };
        return Err(interp.error_at(kind, span).into());
    };

    // An atom after the name is a name for the routine's activation.
    let mut rest = args.rest();
    let activation = rest.first().as_ref().and_then(Value::as_atom);
    if activation.is_some() {
        rest = rest.rest();
    }

    let Some((params, span)) = rest.cells().next() else {
        return Err(interp.wrong_count(expected, args.len()).into());
    };
    let Some(params) = params.as_list().cloned() else {
        let reason = "the parameters have to be in a list";
        return Err(interp
            .error_at(ErrorKind::BadParameters { reason }, span)
            .into());
    };
    let body = rest.rest();
    if body.is_empty() {
        return Err(interp.wrong_count(expected, args.len()).into());
    }
    Params::parse(interp, &params, false)?;

    interp.check_undefined(name)?;
    interp.context.define_routine(Routine {
        name,
        activation,
        params,
        body,
        span: interp.span,
    });
    Ok(first)
}

/// `<TABLE (flags) elements...>` makes a table. The flags are optional.
pub(super) fn table(interp: &mut Interp, args: &[Value]) -> EvalResult {
    build_table(interp, args, false, false)
}

/// `LTABLE` is `TABLE` with the number of elements stored in front.
pub(super) fn ltable(interp: &mut Interp, args: &[Value]) -> EvalResult {
    build_table(interp, args, true, false)
}

/// `PTABLE` is `TABLE` for a table that never changes.
pub(super) fn ptable(interp: &mut Interp, args: &[Value]) -> EvalResult {
    build_table(interp, args, false, true)
}

/// `PLTABLE` is both: the length in front, and never changing.
pub(super) fn pltable(interp: &mut Interp, args: &[Value]) -> EvalResult {
    build_table(interp, args, true, true)
}

fn build_table(interp: &mut Interp, args: &[Value], length: bool, pure: bool) -> EvalResult {
    let (given, elements) = match args.split_first() {
        Some((first, rest)) if first.as_list().is_some() => (first.as_list(), rest),
        _ => (None, args),
    };
    let (mut flags, asked_for_length) = table_flags(interp, given)?;
    flags.pure |= pure;

    let length_prefix = (length || asked_for_length).then_some(element_width(flags));
    add_table(
        interp,
        Table {
            elements: elements.to_vec(),
            repeat: None,
            length_prefix,
            flags,
            span: interp.span,
        },
    )
}

/// `<ITABLE count (flags) elements...>` makes a table by repeating its
/// elements `count` times, or a table of that many zeros if it's given no
/// elements. The count can be preceded by `BYTE` or `WORD`, to store the
/// count in front of the table at that size, or by `NONE`.
pub(super) fn itable(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let mut rest = args;
    let mut length_prefix = None;
    if let Some(atom) = rest.first().and_then(Value::as_atom) {
        length_prefix = match interp.atoms.name(atom) {
            "BYTE" => Some(Width::Byte),
            "WORD" => Some(Width::Word),
            "NONE" => None,
            _ => {
                return Err(interp
                    .wrong_type(args, 0, "BYTE, WORD, NONE, or a FIX")
                    .into());
            }
        };
        rest = &rest[1..];
    }

    let position = args.len() - rest.len();
    let Some((count, mut rest)) = rest.split_first() else {
        return Err(interp
            .wrong_count("a size and maybe more", args.len())
            .into());
    };
    let Some(count) = count.as_fix() else {
        return Err(interp.wrong_type(args, position, "a FIX").into());
    };
    let repeat = match u32::try_from(count) {
        Ok(count @ 1..=65535) => count,
        _ => return Err(interp.error(ErrorKind::BadTableSize).into()),
    };

    let mut given = None;
    if let Some((first, after)) = rest.split_first()
        && first.as_list().is_some()
    {
        given = first.as_list();
        rest = after;
    }
    let (flags, asked_for_length) = table_flags(interp, given)?;
    if asked_for_length && length_prefix.is_none() {
        length_prefix = Some(element_width(flags));
    }

    add_table(
        interp,
        Table {
            elements: rest.to_vec(),
            repeat: Some(repeat),
            length_prefix,
            flags,
            span: interp.span,
        },
    )
}

/// Reads a table's flag list. Returns the flags, and whether `LENGTH` was
/// among them.
fn table_flags(interp: &Interp, given: Option<&List>) -> Result<(TableFlags, bool), MdlError> {
    let mut flags = TableFlags::default();
    let mut length = false;
    let Some(given) = given else {
        return Ok((flags, length));
    };

    for (flag, span) in given.cells() {
        let name = flag.as_atom().map(|atom| interp.atoms.name(atom));
        match name {
            Some("BYTE") => flags.byte = true,
            Some("WORD") => flags.byte = false,
            Some("LENGTH") => length = true,
            Some("PURE") => flags.pure = true,
            Some("LEXV") => flags.lexv = true,
            Some("STRING") => flags.string = true,
            _ => {
                let name = interp.display(&flag).to_string();
                return Err(interp.error_at(ErrorKind::BadTableFlag { name }, span));
            }
        }
    }
    Ok((flags, length))
}

fn element_width(flags: TableFlags) -> Width {
    if flags.byte { Width::Byte } else { Width::Word }
}

fn add_table(interp: &mut Interp, table: Table) -> EvalResult {
    match interp.context.add_table(table) {
        Some(id) => Ok(Value::table(id)),
        None => Err(interp.error(ErrorKind::BadTableSize).into()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{FILE, eval, fail};
    use super::super::{ErrorKind, Interp};
    use crate::reader::Reader;
    use crate::zil::{Definition, Width, ZVersion};

    /// Evaluates source and hands back the evaluator, to look at what got
    /// defined.
    fn define(text: &str) -> Interp {
        let mut interp = Interp::new();
        for node in Reader::new(FILE, text) {
            let node = node.expect("expected the test source to read cleanly");
            if let Err(error) = interp.eval_node(&node) {
                panic!("{text} failed: {error}");
            }
        }
        interp
    }

    fn name(interp: &Interp, atom: super::AtomId) -> &str {
        interp.atoms().name(atom)
    }

    #[test]
    fn version_sets_the_version_and_returns_its_number() {
        assert_eq!(eval("<VERSION ZIP>"), "3");
        assert_eq!(eval("<VERSION EZIP>"), "4");
        assert_eq!(eval("<VERSION XZIP>"), "5");
        assert_eq!(eval("<VERSION 8>"), "8");
        assert_eq!(define("<VERSION XZIP>").context().version(), ZVersion::V5);
        assert_eq!(define("1").context().version(), ZVersion::V3);
    }

    #[test]
    fn version_only_knows_real_versions() {
        assert_eq!(
            fail("<VERSION FOO>"),
            ErrorKind::UnknownVersion {
                found: "FOO".into()
            }
        );
        assert_eq!(
            fail("<VERSION 9>"),
            ErrorKind::UnknownVersion { found: "9".into() }
        );
        assert!(matches!(fail("<VERSION>"), ErrorKind::WrongArgCount { .. }));
        assert!(matches!(
            fail("<VERSION \"ZIP\">"),
            ErrorKind::WrongType { .. }
        ));
    }

    #[test]
    fn version_3_can_ask_for_the_time_on_the_status_line() {
        assert!(define("<VERSION ZIP TIME>").context().time_status());
        assert!(!define("<VERSION ZIP>").context().time_status());
        assert_eq!(fail("<VERSION XZIP TIME>"), ErrorKind::TimeNeedsVersion3);
    }

    #[test]
    fn a_constant_is_recorded_and_becomes_the_atoms_global_value() {
        assert_eq!(eval("<CONSTANT MAX 5>"), "#CONSTANT (MAX 5)");
        assert_eq!(eval("<CONSTANT MAX <+ 2 3>> ,MAX"), "5");

        let interp = define("<CONSTANT MAX 5> <CONSTANT NAME \"Zork\">");
        let constants: Vec<_> = interp
            .context()
            .constants()
            .map(|constant| {
                (
                    name(&interp, constant.name),
                    interp.display(&constant.value).to_string(),
                )
            })
            .collect();
        assert_eq!(
            constants,
            [("MAX", "5".to_owned()), ("NAME", "\"Zork\"".to_owned())]
        );
    }

    #[test]
    fn a_constant_can_be_repeated_but_not_changed() {
        assert_eq!(
            eval("<CONSTANT MAX 5> <CONSTANT MAX 5>"),
            "#CONSTANT (MAX 5)"
        );
        assert_eq!(
            fail("<CONSTANT MAX 5> <CONSTANT MAX 6>"),
            ErrorKind::AlreadyDefined { name: "MAX".into() }
        );
        assert_eq!(
            define("<CONSTANT MAX 5> <CONSTANT MAX 5>")
                .context()
                .constants()
                .count(),
            1
        );
    }

    #[test]
    fn a_constant_takes_over_a_global_value_that_setg_gave() {
        assert_eq!(eval("<SETG MAX 1> <CONSTANT MAX 2> ,MAX"), "2");
    }

    #[test]
    fn constant_checks_what_its_given() {
        assert!(matches!(
            fail("<CONSTANT MAX>"),
            ErrorKind::WrongArgCount { .. }
        ));
        assert!(matches!(
            fail("<CONSTANT MAX 1 2>"),
            ErrorKind::WrongArgCount { .. }
        ));
        assert!(matches!(
            fail("<CONSTANT \"MAX\" 1>"),
            ErrorKind::WrongType { index: 1, .. }
        ));
    }

    #[test]
    fn a_global_is_recorded_but_has_no_value_during_evaluation() {
        assert_eq!(eval("<GLOBAL SCORE 0>"), "#GLOBAL (SCORE 0)");
        assert_eq!(eval("<GLOBAL SCORE 0> <GASSIGNED? SCORE>"), "#FALSE ()");
        assert_eq!(
            fail("<GLOBAL SCORE 0> ,SCORE"),
            ErrorKind::UnassignedGlobal {
                name: "SCORE".into()
            }
        );

        let interp = define("<GLOBAL SCORE 0> <GLOBAL HERE KITCHEN>");
        let globals: Vec<_> = interp
            .context()
            .globals()
            .map(|global| {
                (
                    name(&interp, global.name),
                    interp.display(&global.value).to_string(),
                )
            })
            .collect();
        assert_eq!(
            globals,
            [("SCORE", "0".to_owned()), ("HERE", "KITCHEN".to_owned())]
        );
    }

    #[test]
    fn a_global_leaves_a_value_from_setg_alone() {
        assert_eq!(eval("<SETG SCORE 1> <GLOBAL SCORE 7> ,SCORE"), "1");
    }

    #[test]
    fn global_takes_two_to_four_arguments() {
        assert_eq!(eval("<GLOBAL FLAG <> <> BYTE>"), "#GLOBAL (FLAG #FALSE ())");
        assert!(matches!(
            fail("<GLOBAL SCORE>"),
            ErrorKind::WrongArgCount { .. }
        ));
        assert!(matches!(
            fail("<GLOBAL SCORE 1 2 3 4>"),
            ErrorKind::WrongArgCount { .. }
        ));
    }

    #[test]
    fn a_routine_is_recorded_with_its_body_untouched() {
        assert_eq!(eval("<ROUTINE GO () <RTRUE>>"), "GO");

        let interp =
            define("<ROUTINE GO (A \"OPTIONAL\" B \"AUX\" C) <TELL \"hi\"> <NOT-A-THING .A>>");
        let go = interp.context().routines().next().unwrap();
        assert_eq!(name(&interp, go.name), "GO");
        assert_eq!(go.activation, None);
        assert_eq!(
            interp
                .display(&super::Value::list(go.params.clone()))
                .to_string(),
            "(A \"OPTIONAL\" B \"AUX\" C)"
        );
        assert_eq!(
            interp
                .display(&super::Value::list(go.body.clone()))
                .to_string(),
            "(<TELL \"hi\"> <NOT-A-THING .A>)"
        );
        assert!(go.span.is_some());
    }

    #[test]
    fn a_routine_can_name_its_activation() {
        let interp = define("<ROUTINE GO ACT (X) <RETURN 1 .ACT>>");
        let go = interp.context().routines().next().unwrap();
        assert_eq!(go.activation.map(|atom| name(&interp, atom)), Some("ACT"));
        assert_eq!(go.params.len(), 1);
    }

    #[test]
    fn a_routine_cant_be_called_or_looked_up_during_evaluation() {
        assert_eq!(
            fail("<ROUTINE GO () <RTRUE>> <GO>"),
            ErrorKind::UnassignedCall { name: "GO".into() }
        );
        assert_eq!(
            fail("<ROUTINE GO () <RTRUE>> ,GO"),
            ErrorKind::UnassignedGlobal { name: "GO".into() }
        );
    }

    #[test]
    fn a_read_macro_in_a_routine_body_is_evaluated_as_its_read() {
        let interp = define("<SETG N 3> <ROUTINE GO () <RETURN %<+ ,N 1>>>");
        let go = interp.context().routines().next().unwrap();
        assert_eq!(
            interp
                .display(&super::Value::list(go.body.clone()))
                .to_string(),
            "(<RETURN 4>)"
        );
    }

    #[test]
    fn routine_checks_what_its_given() {
        assert!(matches!(
            fail("<ROUTINE GO>"),
            ErrorKind::WrongArgCount { .. }
        ));
        assert!(matches!(
            fail("<ROUTINE GO ()>"),
            ErrorKind::WrongArgCount { .. }
        ));
        assert!(matches!(
            fail("<ROUTINE GO (1) <RTRUE>>"),
            ErrorKind::BadParameters { .. }
        ));
        assert!(matches!(
            fail("<ROUTINE \"GO\" () <RTRUE>>"),
            ErrorKind::WrongType { index: 1, .. }
        ));
    }

    #[test]
    fn routines_globals_and_constants_share_their_names() {
        for (first, second) in [
            ("<ROUTINE X () <RTRUE>>", "<ROUTINE X () <RFALSE>>"),
            ("<ROUTINE X () <RTRUE>>", "<GLOBAL X 1>"),
            ("<GLOBAL X 1>", "<GLOBAL X 2>"),
            ("<GLOBAL X 1>", "<CONSTANT X 1>"),
            ("<CONSTANT X 1>", "<GLOBAL X 1>"),
            ("<CONSTANT X 1>", "<ROUTINE X () <RTRUE>>"),
        ] {
            assert_eq!(
                fail(&format!("{first} {second}")),
                ErrorKind::AlreadyDefined { name: "X".into() },
                "{first} {second}"
            );
        }
    }

    #[test]
    fn those_names_are_separate_from_functions_and_macros() {
        // ZILF keeps them apart too: a routine and a function can share a
        // name.
        assert_eq!(eval("<DEFINE X () 1> <ROUTINE X () <RTRUE>>"), "X");
        assert_eq!(eval("<ROUTINE X () <RTRUE>> <DEFINE X () 1> <X>"), "1");
    }

    #[test]
    fn redefine_lets_a_definition_replace_an_earlier_one() {
        let interp = define(
            "<CONSTANT C 5> <GLOBAL G 1> <ROUTINE R () <RTRUE>>
             <SET REDEFINE T>
             <CONSTANT C 6> <GLOBAL G 2> <ROUTINE R () <RFALSE>>",
        );
        let context = interp.context();
        assert_eq!(context.constants().next().unwrap().value.as_fix(), Some(6));
        assert_eq!(context.globals().next().unwrap().value.as_fix(), Some(2));
        assert_eq!(context.routines().count(), 1);
        assert_eq!(
            eval("<CONSTANT C 5> <SET REDEFINE T> <CONSTANT C 6> ,C"),
            "6"
        );
    }

    #[test]
    fn redefine_lets_a_name_become_a_different_kind_of_thing() {
        let mut interp = define("<CONSTANT X 5> <SET REDEFINE T> <GLOBAL X 2>");
        let atom = interp.intern("X");
        assert_eq!(
            interp.context().definition(atom),
            Some(Definition::Global(0))
        );
        assert_eq!(interp.context().constants().count(), 0);
    }

    #[test]
    fn redefine_covers_functions_and_macros_too() {
        assert_eq!(
            eval("<DEFINE F () 1> <SET REDEFINE T> <DEFINE F () 2> <F>"),
            "2"
        );
        assert_eq!(
            eval("<DEFMAC M () 1> <SET REDEFINE T> <DEFMAC M () 2> <M>"),
            "2"
        );
        assert_eq!(eval("<SET REDEFINE T> <DEFINE + () 2> <+>"), "2");
    }

    #[test]
    fn redefine_is_a_local_value_and_follows_the_usual_rules() {
        assert_eq!(
            fail("<DEFINE F () 1> <SET REDEFINE T> <SET REDEFINE <>> <DEFINE F () 2>"),
            ErrorKind::AlreadyDefined { name: "F".into() }
        );
        assert_eq!(
            eval("<DEFINE F () 1> <PROG ((REDEFINE T)) <DEFINE F () 2>> <F>"),
            "2"
        );
        // A global value named REDEFINE doesn't count.
        assert_eq!(
            fail("<DEFINE F () 1> <SETG REDEFINE T> <DEFINE F () 2>"),
            ErrorKind::AlreadyDefined { name: "F".into() }
        );
    }

    #[test]
    fn zilch_has_a_global_value_the_way_infocoms_source_expects() {
        assert_eq!(eval("<GASSIGNED? ZILCH>"), "T");
        assert_eq!(eval(",ZILCH"), "T");
    }

    #[test]
    fn a_table_is_a_value_of_its_own_type() {
        assert_eq!(eval("<TABLE 1 2 3>"), "%<TABLE () 1 2 3>");
        assert_eq!(eval("<TYPE <TABLE 1>>"), "TABLE");
        assert_eq!(eval("<PRIMTYPE <TABLE 1>>"), "TABLE");
        assert_eq!(eval("<STRUCTURED? <TABLE 1>>"), "#FALSE ()");
    }

    #[test]
    fn a_table_holds_whatever_its_given() {
        assert_eq!(
            eval("<TABLE FOO \"str\" <TABLE 1> <> (1 2)>"),
            "%<TABLE () FOO \"str\" %<TABLE () 1> #FALSE () (1 2)>"
        );
        assert_eq!(eval("<TABLE>"), "%<TABLE ()>");
    }

    #[test]
    fn a_table_is_only_identical_to_itself() {
        assert_eq!(eval("<SETG TBL <TABLE 1>> <==? ,TBL ,TBL>"), "T");
        assert_eq!(eval("<==? <TABLE 1> <TABLE 1>>"), "#FALSE ()");
        assert_eq!(eval("<=? <TABLE 1> <TABLE 1>>"), "#FALSE ()");
    }

    #[test]
    fn the_table_builders_differ_in_their_flags() {
        assert_eq!(eval("<LTABLE 1 2>"), "%<TABLE (LENGTH) 1 2>");
        assert_eq!(eval("<PTABLE 1 2>"), "%<TABLE (PURE) 1 2>");
        assert_eq!(eval("<PLTABLE 1 2>"), "%<TABLE (LENGTH PURE) 1 2>");
        assert_eq!(eval("<TABLE (PURE) 1 2>"), "%<TABLE (PURE) 1 2>");
        assert_eq!(eval("<TABLE (BYTE) 1 2>"), "%<TABLE (BYTE) 1 2>");
        assert_eq!(eval("<LTABLE (BYTE) 1 2>"), "%<TABLE (BYTE LENGTH) 1 2>");
    }

    #[test]
    fn a_length_in_front_is_the_size_of_the_tables_elements() {
        let interp = define("<LTABLE 1 2> <LTABLE (BYTE) 1 2> <TABLE 1 2>");
        let prefixes: Vec<_> = interp
            .context()
            .tables()
            .map(|(_, table)| table.length_prefix)
            .collect();
        assert_eq!(prefixes, [Some(Width::Word), Some(Width::Byte), None]);
    }

    #[test]
    fn a_table_doesnt_take_flags_it_doesnt_know() {
        assert_eq!(
            fail("<TABLE (FOO) 1>"),
            ErrorKind::BadTableFlag { name: "FOO".into() }
        );
    }

    #[test]
    fn a_byte_is_a_number_marked_to_take_one_byte() {
        assert_eq!(eval("#BYTE 5"), "#BYTE 5");
        assert_eq!(eval("<TYPE #BYTE 5>"), "BYTE");
        assert_eq!(eval("<PRIMTYPE #BYTE 5>"), "FIX");
        assert_eq!(
            eval("<TABLE 0 #BYTE 0 #BYTE 0>"),
            "%<TABLE () 0 #BYTE 0 #BYTE 0>"
        );
    }

    #[test]
    fn itable_repeats_its_elements() {
        assert_eq!(eval("<ITABLE 3>"), "%<ITABLE 3 ()>");
        assert_eq!(eval("<ITABLE 3 0>"), "%<ITABLE 3 () 0>");
        assert_eq!(eval("<ITABLE 2 1 2>"), "%<ITABLE 2 () 1 2>");
        assert_eq!(
            eval("<ITABLE 59 (LEXV) 0 #BYTE 0 #BYTE 0>"),
            "%<ITABLE 59 (LEXV) 0 #BYTE 0 #BYTE 0>"
        );

        let interp = define("<ITABLE 4 7>");
        let (_, table) = interp.context().tables().next().unwrap();
        assert_eq!(table.repeat, Some(4));
        assert_eq!(table.elements.len(), 1);
    }

    #[test]
    fn itable_can_store_its_size_in_front() {
        assert_eq!(eval("<ITABLE BYTE 4>"), "%<ITABLE BYTE 4 ()>");
        assert_eq!(eval("<ITABLE WORD 3>"), "%<ITABLE WORD 3 ()>");
        assert_eq!(eval("<ITABLE NONE 3>"), "%<ITABLE 3 ()>");
        assert_eq!(eval("<ITABLE 3 (LENGTH) 7>"), "%<ITABLE WORD 3 () 7>");
        assert_eq!(
            eval("<ITABLE 4 (BYTE LENGTH) 0>"),
            "%<ITABLE BYTE 4 (BYTE) 0>"
        );
    }

    #[test]
    fn itable_needs_a_sensible_size() {
        assert_eq!(fail("<ITABLE 0>"), ErrorKind::BadTableSize);
        assert_eq!(fail("<ITABLE -1>"), ErrorKind::BadTableSize);
        assert_eq!(fail("<ITABLE 65536>"), ErrorKind::BadTableSize);
        assert!(matches!(fail("<ITABLE>"), ErrorKind::WrongArgCount { .. }));
        assert!(matches!(
            fail("<ITABLE BYTE>"),
            ErrorKind::WrongArgCount { .. }
        ));
        assert!(matches!(
            fail("<ITABLE FOO 3>"),
            ErrorKind::WrongType { .. }
        ));
    }

    #[test]
    fn a_table_can_be_the_value_of_a_global_or_a_constant() {
        assert_eq!(
            eval("<GLOBAL TBL <TABLE 1>>"),
            "#GLOBAL (TBL %<TABLE () 1>)"
        );
        assert_eq!(eval("<CONSTANT TBL <TABLE 1>> <TYPE ,TBL>"), "TABLE");
        // A constant whose value is a fresh table can't be said twice,
        // because the second table isn't the first.
        assert_eq!(
            fail("<CONSTANT TBL <TABLE 1>> <CONSTANT TBL <TABLE 1>>"),
            ErrorKind::AlreadyDefined { name: "TBL".into() }
        );
    }

    #[test]
    fn every_table_ends_up_in_the_context() {
        let interp = define("<GLOBAL A <TABLE 1>> <TABLE 2> <CONSTANT B <LTABLE 3>>");
        assert_eq!(interp.context().tables().count(), 3);
        let context = interp.into_context();
        assert_eq!(context.tables().count(), 3);
    }
}
