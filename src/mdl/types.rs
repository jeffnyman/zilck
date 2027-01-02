//! Types, and going back and forth between values and their text.

use super::atom::known;
use super::error::{ErrorKind, MdlError};
use super::value::{Data, List, Prim, Value};
use super::{EvalResult, Interp};
use crate::reader::Reader;
use crate::source::FileId;

impl Interp {
    /// The storage a type is built on, if there is such a type.
    fn prim_of(&self, args: &[Value], index: usize) -> Result<Prim, MdlError> {
        let ty = self.atom_arg(args, index)?;
        self.types.get(&ty).copied().ok_or_else(|| {
            let name = self.atoms.name(ty).to_owned();
            self.error(ErrorKind::UnknownType { name })
        })
    }

    /// Reads values out of a string. Nothing read this way remembers a
    /// place in the source, since it didn't come from any.
    fn parse_text(&mut self, text: &str, all: bool) -> Result<Vec<Value>, MdlError> {
        let was_detached = std::mem::replace(&mut self.detached, true);
        let result = self.parse_detached(text, all);
        self.detached = was_detached;
        result
    }

    fn parse_detached(&mut self, text: &str, all: bool) -> Result<Vec<Value>, MdlError> {
        let mut values = Vec::new();
        for node in Reader::new(FileId::new(u32::MAX), text) {
            let node = node.map_err(|error| {
                let message = error.to_string();
                self.error(ErrorKind::ParseFailed { message })
            })?;
            values.extend(self.convert(&node)?);
            if !all && !values.is_empty() {
                values.truncate(1);
                break;
            }
        }
        Ok(values)
    }
}

/// The name of the type whose storage a value is built on. These are the
/// names ZILF gives, which is why a character claims to be a `FIX`.
fn prim_name(prim: Prim) -> super::AtomId {
    match prim {
        Prim::Fix | Prim::Char => known::FIX,
        Prim::Atom => known::ATOM,
        Prim::String | Prim::Builtin => known::STRING,
        Prim::List => known::LIST,
        Prim::Vector => known::VECTOR,
        Prim::Frame => known::ACTIVATION,
        Prim::Table => known::TABLE,
    }
}

/// `<CHTYPE value type>` is the same data under another type. The new type
/// has to be built on the same storage, except that a number and a
/// character can each be turned into the other.
pub(super) fn chtype(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    let ty = interp.atom_arg(args, 1)?;
    let target = interp.prim_of(args, 1)?;
    let value = &args[0];

    let converted = match (value.data(), target) {
        _ if value.prim() == target => Some(value.clone()),
        (Data::Char(ch), Prim::Fix) => i32::try_from(u32::from(*ch)).ok().map(Value::fix),
        (Data::Fix(code), Prim::Char) => u32::try_from(*code)
            .ok()
            .and_then(char::from_u32)
            .map(Value::character),
        _ => None,
    };
    match converted {
        Some(converted) => Ok(converted.with_type(ty)),
        None => {
            let kind = ErrorKind::TypeMismatch {
                ty: interp.atoms.name(ty).to_owned(),
                found: interp.type_name(value),
            };
            Err(interp.error(kind).into())
        }
    }
}

/// `<NEWTYPE name type>` makes a new type built on the same storage as an
/// existing one.
pub(super) fn newtype(interp: &mut Interp, args: &[Value]) -> EvalResult {
    if !(2..=3).contains(&args.len()) {
        return Err(interp.wrong_count("2 or 3 arguments", args.len()).into());
    }
    let ty = interp.atom_arg(args, 0)?;
    let prim = interp.prim_of(args, 1)?;
    if interp.types.contains_key(&ty) {
        let name = interp.atoms.name(ty).to_owned();
        return Err(interp.error(ErrorKind::TypeAlreadyDefined { name }).into());
    }
    interp.types.insert(ty, prim);
    Ok(args[0].clone())
}

/// `<PRIMTYPE value>` names the type a value's storage is built on.
pub(super) fn primtype(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    Ok(Value::atom(prim_name(args[0].prim())))
}

/// `<TYPEPRIM type>` is `PRIMTYPE` for a type instead of a value.
pub(super) fn typeprim(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    Ok(Value::atom(prim_name(interp.prim_of(args, 0)?)))
}

/// `<TYPE? value types...>` is the first of the types that the value is, or
/// false if it's none of them.
pub(super) fn is_type(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let [value, types @ ..] = args else {
        return Err(interp.wrong_count("a value and at least 1 type", 0).into());
    };
    if types.is_empty() {
        return Err(interp.wrong_count("a value and at least 1 type", 1).into());
    }
    for index in 1..args.len() {
        interp.atom_arg(args, index)?;
    }
    Ok(types
        .iter()
        .find(|ty| ty.as_atom() == Some(value.ty()))
        .cloned()
        .unwrap_or_else(Value::falsy))
}

/// `<VALID-TYPE? atom>` is the atom if it names a type, and false if not.
pub(super) fn is_valid_type(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let ty = interp.atom_arg(args, 0)?;
    Ok(if interp.types.contains_key(&ty) {
        args[0].clone()
    } else {
        Value::falsy()
    })
}

pub(super) fn is_structured(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    Ok(Value::from_bool(matches!(
        args[0].prim(),
        Prim::List | Prim::Vector | Prim::String
    )))
}

pub(super) fn is_applicable(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let ty = args[0].ty();
    Ok(Value::from_bool(
        args[0].prim() == Prim::Builtin
            || ty == known::FUNCTION
            || ty == known::MACRO
            || ty == known::FIX,
    ))
}

/// `<SPNAME atom>` is the atom's name as a string. `PNAME` is the same
/// thing.
pub(super) fn spname(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let atom = interp.atom_arg(args, 0)?;
    Ok(Value::string(interp.atoms.name(atom)))
}

/// `<PARSE string>` reads the first value written in a string.
pub(super) fn parse(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let text = text_arg(interp, args)?;
    match interp.parse_text(&text, false)?.pop() {
        Some(value) => Ok(value),
        None => Err(interp.error(ErrorKind::NothingToParse).into()),
    }
}

/// `<LPARSE string>` reads every value written in a string, as a list.
pub(super) fn lparse(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let text = text_arg(interp, args)?;
    let values = interp.parse_text(&text, true)?;
    Ok(Value::list(List::from_values(values)))
}

fn text_arg(interp: &Interp, args: &[Value]) -> Result<String, MdlError> {
    if args.is_empty() {
        return Err(interp.wrong_count("a string to read from", 0));
    }
    args[0]
        .as_string()
        .map(super::MdlString::text)
        .ok_or_else(|| interp.wrong_type(args, 0, "a STRING"))
}

/// `<UNPARSE value>` is the value written out as a string.
pub(super) fn unparse(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let text = interp.display(&args[0]).to_string();
    Ok(Value::string(&text))
}

/// `<ASCII x>` turns a character into its code, or a code into its
/// character.
pub(super) fn ascii(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let converted = match args[0].data() {
        Data::Char(ch) if args[0].ty() == known::CHARACTER => {
            i32::try_from(u32::from(*ch)).ok().map(Value::fix)
        }
        Data::Fix(code) if args[0].ty() == known::FIX => u32::try_from(*code)
            .ok()
            .and_then(char::from_u32)
            .map(Value::character),
        _ => None,
    };
    converted.ok_or_else(|| {
        interp
            .wrong_type(args, 0, "a CHARACTER or the FIX for one")
            .into()
    })
}

/// `<GETPROP item indicator>` looks up what `PUTPROP` associated with that
/// pair, or false if nothing was.
pub(super) fn getprop(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    Ok(interp
        .association(&args[0], &args[1])
        .map_or_else(Value::falsy, |index| interp.associations[index].2.clone()))
}

/// `<PUTPROP item indicator value>` associates a value with a pair of
/// objects and returns the item. Without a value, it removes the
/// association and returns what it was.
pub(super) fn putprop(interp: &mut Interp, args: &[Value]) -> EvalResult {
    if !(2..=3).contains(&args.len()) {
        return Err(interp.wrong_count("2 or 3 arguments", args.len()).into());
    }
    let existing = interp.association(&args[0], &args[1]);
    match (args.get(2), existing) {
        (Some(value), Some(index)) => interp.associations[index].2 = value.clone(),
        (Some(value), None) => {
            interp
                .associations
                .push((args[0].clone(), args[1].clone(), value.clone()));
        }
        (None, Some(index)) => return Ok(interp.associations.swap_remove(index).2),
        (None, None) => return Ok(Value::falsy()),
    }
    Ok(args[0].clone())
}

impl Interp {
    fn association(&self, item: &Value, indicator: &Value) -> Option<usize> {
        self.associations
            .iter()
            .position(|(i, ind, _)| i.is_identical(item) && ind.is_identical(indicator))
    }
}

#[cfg(test)]
mod tests {
    use super::super::ErrorKind;
    use super::super::testing::{eval, fail, run};

    #[test]
    fn chtype_changes_the_type_and_keeps_the_data() {
        assert_eq!(eval("<CHTYPE '(1 2) FORM>"), "<1 2>");
        assert_eq!(eval("<CHTYPE '<A B> LIST>"), "(A B)");
        assert_eq!(eval("<CHTYPE '(1) FALSE>"), "#FALSE (1)");
        assert_eq!(eval("<EVAL <CHTYPE '(+ 1 2) FORM>>"), "3");
        assert_eq!(eval("<CHTYPE '<A> SEGMENT>"), "!<A>");
        assert_eq!(eval("<CHTYPE '(1 2) SPLICE>"), "#SPLICE (1 2)");
    }

    #[test]
    fn chtype_shares_storage_with_the_original() {
        assert_eq!(
            eval("<SET L '(1 2)> <PUT <CHTYPE .L FORM> 1 9> .L"),
            "(9 2)"
        );
    }

    #[test]
    fn chtype_needs_a_type_built_on_the_same_storage() {
        assert_eq!(
            fail("<CHTYPE 5 LIST>"),
            ErrorKind::TypeMismatch {
                ty: "LIST".into(),
                found: "FIX".into()
            }
        );
        assert_eq!(
            fail("<CHTYPE '(1 2) VECTOR>"),
            ErrorKind::TypeMismatch {
                ty: "VECTOR".into(),
                found: "LIST".into()
            }
        );
        assert!(matches!(
            fail("<CHTYPE FOO FIX>"),
            ErrorKind::TypeMismatch { .. }
        ));
        assert_eq!(
            fail("<CHTYPE 5 FROB>"),
            ErrorKind::UnknownType {
                name: "FROB".into()
            }
        );
    }

    #[test]
    fn a_number_and_a_character_can_be_turned_into_each_other() {
        assert_eq!(eval("<CHTYPE 65 CHARACTER>"), "!\\A");
        assert_eq!(eval("<CHTYPE !\\A FIX>"), "65");
        assert!(matches!(
            fail("<CHTYPE -1 CHARACTER>"),
            ErrorKind::TypeMismatch { .. }
        ));
    }

    #[test]
    fn a_function_can_be_made_out_of_a_list() {
        assert_eq!(eval("<<CHTYPE '((X) <+ .X 1>) FUNCTION> 4>"), "5");
    }

    #[test]
    fn newtype_makes_a_type_that_values_can_be_given() {
        assert_eq!(eval("<NEWTYPE ROOMISH LIST>"), "ROOMISH");
        assert_eq!(
            eval("<NEWTYPE ROOMISH LIST> <CHTYPE '(1 2) ROOMISH>"),
            "#ROOMISH (1 2)"
        );
        assert_eq!(
            eval("<NEWTYPE ROOMISH LIST> <TYPE <CHTYPE '(1 2) ROOMISH>>"),
            "ROOMISH"
        );
        assert_eq!(eval("<NEWTYPE NUM FIX> <CHTYPE 5 NUM>"), "#NUM 5");
        assert_eq!(eval("<NEWTYPE AT ATOM> <CHTYPE XYZ AT>"), "#AT XYZ");
        assert_eq!(eval("<NEWTYPE ST STRING> <CHTYPE \"hi\" ST>"), "#ST \"hi\"");
        assert_eq!(eval("<NEWTYPE VT VECTOR> <CHTYPE '[1] VT>"), "#VT [1]");
    }

    #[test]
    fn a_new_type_can_be_written_directly_in_source() {
        assert_eq!(
            eval("<NEWTYPE ROOMISH LIST> #ROOMISH (3 4)"),
            "#ROOMISH (3 4)"
        );
    }

    #[test]
    fn a_new_type_is_built_on_the_storage_of_the_type_it_names() {
        assert_eq!(
            eval("<NEWTYPE THING FORM> <PRIMTYPE <CHTYPE '(1) THING>>"),
            "LIST"
        );
    }

    #[test]
    fn a_value_of_a_new_type_still_works_as_a_structure() {
        let define = "<NEWTYPE ROOMISH LIST> <SET R <CHTYPE '(3 4) ROOMISH>>";

        assert_eq!(eval(&format!("{define} <NTH .R 2>")), "4");
        assert_eq!(eval(&format!("{define} <REST .R>")), "(4)");
        assert_eq!(eval(&format!("{define} <LENGTH .R>")), "2");
        assert_eq!(
            eval(&format!("{define} <=? .R <CHTYPE '(3 4) ROOMISH>>")),
            "T"
        );
        assert_eq!(eval(&format!("{define} <=? .R '(3 4)>")), "#FALSE ()");
    }

    #[test]
    fn a_value_of_a_new_type_evaluates_to_itself() {
        assert_eq!(
            eval("<NEWTYPE ROOMISH LIST> <EVAL <CHTYPE '(<+ 1 2>) ROOMISH>>"),
            "#ROOMISH (<+ 1 2>)"
        );
    }

    #[test]
    fn a_value_of_a_new_type_is_not_what_it_is_built_on() {
        assert!(matches!(
            fail("<NEWTYPE NUM FIX> <+ 1 <CHTYPE 7 NUM>>"),
            ErrorKind::WrongType { builtin: "+", .. }
        ));
        assert_eq!(
            fail("<NEWTYPE ROOMISH LIST> <<CHTYPE '(1 2) ROOMISH> 1>"),
            ErrorKind::NotApplicable {
                ty: "ROOMISH".into()
            }
        );
    }

    #[test]
    fn a_type_can_only_be_made_once_and_only_on_a_real_type() {
        assert_eq!(
            fail("<NEWTYPE ROOMISH LIST> <NEWTYPE ROOMISH VECTOR>"),
            ErrorKind::TypeAlreadyDefined {
                name: "ROOMISH".into()
            }
        );
        assert_eq!(
            fail("<NEWTYPE FIX LIST>"),
            ErrorKind::TypeAlreadyDefined { name: "FIX".into() }
        );
        assert_eq!(
            fail("<NEWTYPE THING BARBAZ>"),
            ErrorKind::UnknownType {
                name: "BARBAZ".into()
            }
        );
    }

    /// These are ZILF's answers. A character is stored as a number there,
    /// and a built-in as its name.
    #[test]
    fn primtype_names_the_storage_under_a_value() {
        assert_eq!(eval("<PRIMTYPE 5>"), "FIX");
        assert_eq!(eval("<PRIMTYPE '<A>>"), "LIST");
        assert_eq!(eval("<PRIMTYPE <>>"), "LIST");
        assert_eq!(eval("<PRIMTYPE \"s\">"), "STRING");
        assert_eq!(eval("<PRIMTYPE FOO>"), "ATOM");
        assert_eq!(eval("<PRIMTYPE '[1]>"), "VECTOR");
        assert_eq!(eval("<PRIMTYPE !\\a>"), "FIX");
        assert_eq!(eval("<PRIMTYPE ,+>"), "STRING");
        assert_eq!(eval("<DEFINE F () 1> <PRIMTYPE ,F>"), "LIST");
    }

    #[test]
    fn typeprim_names_the_storage_under_a_type() {
        assert_eq!(eval("<TYPEPRIM FORM>"), "LIST");
        assert_eq!(eval("<NEWTYPE ROOMISH LIST> <TYPEPRIM ROOMISH>"), "LIST");
        assert_eq!(
            fail("<TYPEPRIM NOPE>"),
            ErrorKind::UnknownType {
                name: "NOPE".into()
            }
        );
    }

    #[test]
    fn type_test_gives_the_type_that_matched() {
        assert_eq!(eval("<TYPE? 5 FIX>"), "FIX");
        assert_eq!(eval("<TYPE? 5 ATOM FIX>"), "FIX");
        assert_eq!(eval("<TYPE? 5 ATOM>"), "#FALSE ()");
        assert_eq!(eval("<TYPE? 5 NOPE>"), "#FALSE ()");
        assert!(matches!(
            fail("<TYPE? 5>"),
            ErrorKind::WrongArgCount {
                builtin: "TYPE?",
                ..
            }
        ));
    }

    #[test]
    fn valid_type_says_whether_an_atom_names_a_type() {
        assert_eq!(eval("<VALID-TYPE? FIX>"), "FIX");
        assert_eq!(eval("<VALID-TYPE? NOPE>"), "#FALSE ()");
        assert_eq!(
            eval("<NEWTYPE ROOMISH LIST> <VALID-TYPE? ROOMISH>"),
            "ROOMISH"
        );
    }

    #[test]
    fn structured_and_applicable_sort_values_into_kinds() {
        assert_eq!(
            eval("(<STRUCTURED? '(1)> <STRUCTURED? \"a\"> <STRUCTURED? <>>)"),
            "(T T T)"
        );
        assert_eq!(
            eval("(<STRUCTURED? 5> <STRUCTURED? FOO>)"),
            "(#FALSE () #FALSE ())"
        );
        assert_eq!(
            eval("<DEFINE F () 1> (<APPLICABLE? ,+> <APPLICABLE? ,F> <APPLICABLE? 5>)"),
            "(T T T)"
        );
        assert_eq!(
            eval("(<APPLICABLE? FOO> <APPLICABLE? '(1)>)"),
            "(#FALSE () #FALSE ())"
        );
    }

    #[test]
    fn the_name_of_an_atom_is_a_string() {
        assert_eq!(eval("<SPNAME FOO>"), "\"FOO\"");
        assert_eq!(eval("<PNAME FOO>"), "\"FOO\"");
    }

    #[test]
    fn parse_reads_a_value_out_of_a_string() {
        assert_eq!(eval("<PARSE \"FOO\">"), "FOO");
        assert_eq!(eval("<PARSE \"<+ 1 2>\">"), "<+ 1 2>");
        assert_eq!(eval("<PARSE \"12\">"), "12");
        assert_eq!(eval("<==? <PARSE \"FOO\"> FOO>"), "T");
        assert_eq!(eval("<PARSE \"A B\">"), "A");
        assert_eq!(eval("<EVAL <PARSE \"<+ 1 2>\">>"), "3");
    }

    #[test]
    fn lparse_reads_every_value_in_a_string() {
        assert_eq!(eval("<LPARSE \"A <B> 3\">"), "(A <B> 3)");
        assert_eq!(eval("<LPARSE \"\">"), "()");
    }

    #[test]
    fn parse_needs_something_it_can_read() {
        assert_eq!(fail("<PARSE \"\">"), ErrorKind::NothingToParse);
        assert_eq!(fail("<PARSE \"; comment\">"), ErrorKind::NothingToParse);
        assert!(matches!(
            fail("<PARSE \"<A\">"),
            ErrorKind::ParseFailed { .. }
        ));
    }

    /// Text that comes out of a string has no place in the source, so an
    /// error in it points at whatever was being evaluated, not at some
    /// unrelated spot the same distance into the file.
    #[test]
    fn an_error_in_parsed_text_points_at_the_form_that_ran_it() {
        let text = "      <EVAL <PARSE \"<FROTZ>\">>";
        let span = run(text).unwrap_err().span.expect("expected a span");

        assert_eq!((span.start, span.end), (6, 30));

        let text = "      <PARSE \"#NOPE 5\">";
        let span = run(text).unwrap_err().span.expect("expected a span");

        assert_eq!((span.start, span.end), (6, 23));
    }

    #[test]
    fn unparse_writes_a_value_out_as_a_string() {
        assert_eq!(eval("<UNPARSE '<+ 1 2>>"), "\"<+ 1 2>\"");
        assert_eq!(eval("<UNPARSE FOO>"), "\"FOO\"");
        assert_eq!(eval("<UNPARSE \"s\">"), "\"\\\"s\\\"\"");
        assert_eq!(eval("<UNPARSE 12>"), "\"12\"");
        assert_eq!(
            eval("<PARSE <UNPARSE '(1 \"two\" !\\3)>>"),
            "(1 \"two\" !\\3)"
        );
    }

    #[test]
    fn ascii_goes_between_characters_and_their_codes() {
        assert_eq!(eval("<ASCII !\\A>"), "65");
        assert_eq!(eval("<ASCII 66>"), "!\\B");
        assert!(matches!(
            fail("<ASCII \"A\">"),
            ErrorKind::WrongType {
                builtin: "ASCII",
                ..
            }
        ));
    }

    #[test]
    fn putprop_associates_a_value_with_a_pair_of_objects() {
        assert_eq!(eval("<GETPROP FOO BAR>"), "#FALSE ()");
        assert_eq!(eval("<PUTPROP FOO BAR 5>"), "FOO");
        assert_eq!(eval("<PUTPROP FOO BAR 5> <GETPROP FOO BAR>"), "5");
        assert_eq!(eval("<PUTPROP FOO BAR 5> <GETPROP FOO BAZ>"), "#FALSE ()");
        assert_eq!(
            eval("<PUTPROP FOO BAR 5> <PUTPROP FOO BAR 6> <GETPROP FOO BAR>"),
            "6"
        );
    }

    #[test]
    fn putprop_without_a_value_takes_the_association_away() {
        assert_eq!(eval("<PUTPROP FOO BAR 5> <PUTPROP FOO BAR>"), "5");
        assert_eq!(
            eval("<PUTPROP FOO BAR 5> <PUTPROP FOO BAR> <GETPROP FOO BAR>"),
            "#FALSE ()"
        );
        assert_eq!(eval("<PUTPROP FOO BAR>"), "#FALSE ()");
    }

    #[test]
    fn associations_go_by_the_very_same_object() {
        assert_eq!(
            eval("<SET L '(1)> <PUTPROP .L KIND ROOM> <GETPROP .L KIND>"),
            "ROOM"
        );
        assert_eq!(
            eval("<PUTPROP '(1) KIND ROOM> <GETPROP '(1) KIND>"),
            "#FALSE ()"
        );
    }
}
