//! Taking structures apart, changing them, and building new ones.
//!
//! Lists, vectors, and strings all answer to the same operations. Which one
//! a value is depends on its storage, not its type, so a `FORM` or a type
//! made with `NEWTYPE` works wherever a list does.

use super::error::{ErrorKind, MdlError, Unwind};
use super::value::{Data, List, MdlString, MdlVector, Value};
use super::{EvalResult, Interp};

/// A structure of any of the three kinds.
enum Seq {
    List(List),
    Vector(MdlVector),
    String(MdlString),
}

impl Seq {
    fn of(value: &Value) -> Option<Seq> {
        match value.data() {
            Data::List(list) => Some(Seq::List(list.clone())),
            Data::Vector(vector) => Some(Seq::Vector(vector.clone())),
            Data::String(text) => Some(Seq::String(text.clone())),
            _ => None,
        }
    }

    fn len(&self) -> usize {
        match self {
            Seq::List(list) => list.len(),
            Seq::Vector(vector) => vector.len(),
            Seq::String(text) => text.len(),
        }
    }

    /// The element at an index, counting from zero.
    fn get(&self, index: usize) -> Option<Value> {
        match self {
            Seq::List(list) => list.rest_by(index)?.first(),
            Seq::Vector(vector) => vector.get(index),
            Seq::String(text) => text.get(index).map(Value::character),
        }
    }

    /// The structure without its first `count` elements, if it has that
    /// many.
    fn rest_by(&self, count: usize) -> Option<Seq> {
        match self {
            Seq::List(list) => list.rest_by(count).map(Seq::List),
            Seq::Vector(vector) => vector.rest_by(count).map(Seq::Vector),
            Seq::String(text) => text.rest_by(count).map(Seq::String),
        }
    }

    /// The elements, copied out.
    fn items(&self) -> Vec<Value> {
        match self {
            Seq::List(list) => list.iter().collect(),
            Seq::Vector(vector) => vector.to_vec(),
            Seq::String(text) => text.text().chars().map(Value::character).collect(),
        }
    }

    /// A new structure of the same kind holding these elements. Returns
    /// `None` if this is a string and they aren't all characters.
    fn rebuild(&self, items: Vec<Value>) -> Option<Value> {
        match self {
            Seq::List(_) => Some(Value::list(List::from_values(items))),
            Seq::Vector(_) => Some(Value::vector(items)),
            Seq::String(_) => {
                let text: Option<String> = items.iter().map(as_character).collect();
                text.map(|text| Value::string(&text))
            }
        }
    }

    /// This structure as a plain `LIST`, `VECTOR`, or `STRING`.
    fn into_value(self) -> Value {
        match self {
            Seq::List(list) => Value::list(list),
            Seq::Vector(vector) => Value::from_vector(vector),
            Seq::String(text) => Value::from_string(text),
        }
    }
}

fn as_character(value: &Value) -> Option<char> {
    match value.data() {
        Data::Char(ch) => Some(*ch),
        _ => None,
    }
}

impl Interp {
    fn seq_arg(&self, args: &[Value], index: usize) -> Result<Seq, MdlError> {
        args.get(index)
            .and_then(Seq::of)
            .ok_or_else(|| self.wrong_type(args, index, "a structure"))
    }

    /// An optional count argument, which can't be negative.
    fn count_arg(&self, args: &[Value], index: usize, default: usize) -> Result<usize, MdlError> {
        if index >= args.len() {
            return Ok(default);
        }
        usize::try_from(self.fix_arg(args, index)?).map_err(|_| self.out_of_range())
    }

    fn out_of_range(&self) -> MdlError {
        self.error(ErrorKind::OutOfRange {
            builtin: self.calling,
        })
    }

    fn expect_between(
        &self,
        args: &[Value],
        least: usize,
        most: usize,
        expected: &'static str,
    ) -> Result<(), MdlError> {
        if (least..=most).contains(&args.len()) {
            Ok(())
        } else {
            Err(self.wrong_count(expected, args.len()))
        }
    }
}

/// `<NTH structure n>` is the `n`th element, counting from one. Without
/// `n`, the first.
pub(super) fn nth(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_between(args, 1, 2, "1 or 2 arguments")?;
    let seq = interp.seq_arg(args, 0)?;
    let position = interp.count_arg(args, 1, 1)?;
    position
        .checked_sub(1)
        .and_then(|index| seq.get(index))
        .ok_or_else(|| interp.out_of_range().into())
}

/// `<REST structure n>` is the structure without its first `n` elements,
/// sharing what's left with the original. Without `n`, one element.
pub(super) fn rest(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_between(args, 1, 2, "1 or 2 arguments")?;
    let seq = interp.seq_arg(args, 0)?;
    let count = interp.count_arg(args, 1, 1)?;
    match seq.rest_by(count) {
        Some(rest) => Ok(rest.into_value()),
        None => Err(interp.out_of_range().into()),
    }
}

/// `<PUT structure n value>` replaces the `n`th element, in place, and
/// returns the structure.
pub(super) fn put(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 3, "exactly 3 arguments")?;
    let seq = interp.seq_arg(args, 0)?;
    let position = interp.count_arg(args, 1, 1)?;
    let Some(index) = position.checked_sub(1) else {
        return Err(interp.out_of_range().into());
    };

    let value = args[2].clone();
    let done = match &seq {
        Seq::List(list) => list
            .rest_by(index)
            .is_some_and(|cell| cell.put_first(value)),
        Seq::Vector(vector) => vector.put(index, value),
        Seq::String(text) => {
            let Some(ch) = as_character(&value) else {
                return Err(interp.wrong_type(args, 2, "a CHARACTER").into());
            };
            text.put(index, ch)
        }
    };
    if done {
        Ok(args[0].clone())
    } else {
        Err(interp.out_of_range().into())
    }
}

/// `<PUTREST list rest>` replaces everything after the first element of a
/// list, in place, and returns the list.
pub(super) fn putrest(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    let (Some(Seq::List(list)), Some(Seq::List(rest))) = (Seq::of(&args[0]), Seq::of(&args[1]))
    else {
        let index = usize::from(matches!(Seq::of(&args[0]), Some(Seq::List(_))));
        return Err(interp.wrong_type(args, index, "a list").into());
    };
    if list.put_rest(rest) {
        Ok(args[0].clone())
    } else {
        Err(interp.out_of_range().into())
    }
}

/// `<BACK structure n>` undoes a `REST`, for vectors and strings. Without
/// `n`, one element.
pub(super) fn back(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_between(args, 1, 2, "1 or 2 arguments")?;
    let count = interp.count_arg(args, 1, 1)?;
    let backed = match args[0].data() {
        Data::Vector(vector) => vector.back(count).map(Value::from_vector),
        Data::String(text) => text.back(count).map(Value::from_string),
        _ => return Err(interp.wrong_type(args, 0, "a vector or a string").into()),
    };
    backed.ok_or_else(|| interp.out_of_range().into())
}

/// `<TOP structure>` undoes every `REST`, for vectors and strings.
pub(super) fn top(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let topped = match args[0].data() {
        Data::Vector(vector) => (0..)
            .map_while(|count| vector.back(count))
            .last()
            .map(Value::from_vector),
        Data::String(text) => (0..)
            .map_while(|count| text.back(count))
            .last()
            .map(Value::from_string),
        _ => return Err(interp.wrong_type(args, 0, "a vector or a string").into()),
    };
    topped.ok_or_else(|| interp.out_of_range().into())
}

pub(super) fn length(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let seq = interp.seq_arg(args, 0)?;
    Ok(fix_from(seq.len()))
}

/// `<LENGTH? structure n>` is the length if it's no more than `n`, and false
/// otherwise.
pub(super) fn length_at_most(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    let seq = interp.seq_arg(args, 0)?;
    let limit = interp.fix_arg(args, 1)?;
    let length = fix_from(seq.len());
    Ok(match length.as_fix() {
        Some(length) if length <= limit => Value::fix(length),
        _ => Value::falsy(),
    })
}

pub(super) fn is_empty(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let seq = interp.seq_arg(args, 0)?;
    Ok(Value::from_bool(seq.rest_by(1).is_none()))
}

fn fix_from(count: usize) -> Value {
    Value::fix(i32::try_from(count).unwrap_or(i32::MAX))
}

/// `<CONS value list>` is a new list with `value` in front of `list`, which
/// it shares.
pub(super) fn cons(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    let Some(rest) = args[1].as_list() else {
        return Err(interp.wrong_type(args, 1, "a LIST").into());
    };
    let list = List::from_values([args[0].clone()]);
    list.put_rest(rest.clone());
    Ok(Value::list(list))
}

pub(super) fn form(_interp: &mut Interp, args: &[Value]) -> EvalResult {
    Ok(Value::form(List::from_values(args.iter().cloned())))
}

/// `<STRING parts...>` joins strings and characters into a new string.
pub(super) fn string(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let mut text = String::new();
    for (index, part) in args.iter().enumerate() {
        match part.data() {
            Data::String(piece) => text.push_str(&piece.text()),
            Data::Char(ch) => text.push(*ch),
            _ => {
                return Err(interp
                    .wrong_type(args, index, "a STRING or a CHARACTER")
                    .into());
            }
        }
    }
    Ok(Value::string(&text))
}

/// Evaluates the fill expression of `ILIST` and friends once per element.
fn fill(interp: &mut Interp, args: &[Value]) -> Result<Vec<Value>, Unwind> {
    interp.expect_between(args, 1, 2, "1 or 2 arguments")?;
    let count = interp.count_arg(args, 0, 0)?;
    let mut items = Vec::new();
    for _ in 0..count {
        items.push(match args.get(1) {
            Some(expr) => interp.eval_inner(expr)?,
            None => Value::falsy(),
        });
    }
    Ok(items)
}

/// `<ILIST n expr>` is a list of `n` elements, each the value of `expr`
/// evaluated afresh. Without `expr`, each is false.
pub(super) fn ilist(interp: &mut Interp, args: &[Value]) -> EvalResult {
    Ok(Value::list(List::from_values(fill(interp, args)?)))
}

pub(super) fn ivector(interp: &mut Interp, args: &[Value]) -> EvalResult {
    Ok(Value::vector(fill(interp, args)?))
}

/// `<ISTRING n expr>` is a string of `n` characters. Without `expr`, each is
/// a space.
pub(super) fn istring(interp: &mut Interp, args: &[Value]) -> EvalResult {
    if args.len() == 1 {
        let count = interp.count_arg(args, 0, 0)?;
        return Ok(Value::string(&" ".repeat(count)));
    }
    let items = fill(interp, args)?;
    let text: Option<String> = items.iter().map(as_character).collect();
    match text {
        Some(text) => Ok(Value::string(&text)),
        None => Err(interp
            .wrong_type(args, 1, "something that gives a CHARACTER")
            .into()),
    }
}

/// `<MEMQ value structure>` looks for the very same object in a structure
/// and returns the structure from there on, or false.
pub(super) fn memq(interp: &mut Interp, args: &[Value]) -> EvalResult {
    find(interp, args, Value::is_identical)
}

/// `<MEMBER value structure>` is `MEMQ`, except things only have to be
/// equal. A string is also found inside a longer string.
pub(super) fn member(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    if let (Data::String(needle), Data::String(text)) = (args[0].data(), args[1].data()) {
        let (needle, hay) = (needle.text(), text.text());
        let found = hay.find(&needle).map(|at| hay[..at].chars().count());
        return Ok(found
            .and_then(|skip| text.rest_by(skip))
            .map_or_else(Value::falsy, Value::from_string));
    }
    find(interp, args, Value::is_equal)
}

fn find(interp: &mut Interp, args: &[Value], same: fn(&Value, &Value) -> bool) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    let seq = interp.seq_arg(args, 1)?;
    let found = seq.items().iter().position(|item| same(item, &args[0]));
    Ok(found
        .and_then(|skip| seq.rest_by(skip))
        .map_or_else(Value::falsy, Seq::into_value))
}

/// `<SUBSTRUC structure skip count>` copies part of a structure into a new
/// one: `count` elements, after skipping `skip`. Without them, all of it.
pub(super) fn substruc(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_between(args, 1, 3, "1 to 3 arguments")?;
    let seq = interp.seq_arg(args, 0)?;
    let skip = interp.count_arg(args, 1, 0)?;
    let Some(rest) = seq.rest_by(skip) else {
        return Err(interp.out_of_range().into());
    };
    let mut items = rest.items();
    let count = interp.count_arg(args, 2, items.len())?;
    if count > items.len() {
        return Err(interp.out_of_range().into());
    }
    items.truncate(count);
    seq.rebuild(items)
        .ok_or_else(|| interp.out_of_range().into())
}

#[cfg(test)]
mod tests {
    use super::super::ErrorKind;
    use super::super::testing::{eval, fail};

    fn out_of_range(builtin: &'static str) -> ErrorKind {
        ErrorKind::OutOfRange { builtin }
    }

    #[test]
    fn nth_picks_an_element_counting_from_one() {
        assert_eq!(eval("<NTH '(1 2 3) 2>"), "2");
        assert_eq!(eval("<NTH '[1 2 3] 3>"), "3");
        assert_eq!(eval("<NTH \"abc\" 1>"), "!\\a");
        assert_eq!(eval("<NTH '<A B> 2>"), "B");
        assert_eq!(eval("<NTH '(7 8)>"), "7");
    }

    #[test]
    fn nth_past_the_end_is_an_error() {
        assert_eq!(fail("<NTH '(1 2) 3>"), out_of_range("NTH"));
        assert_eq!(fail("<NTH '() 1>"), out_of_range("NTH"));
    }

    /// ZILF quietly gives the first element for `<NTH s 0>`. There's no
    /// element zero, so this calls it what it is.
    #[test]
    fn there_is_no_element_zero() {
        assert_eq!(fail("<NTH '(1 2) 0>"), out_of_range("NTH"));
        assert_eq!(fail("<PUT '(1 2) 0 9>"), out_of_range("PUT"));
    }

    #[test]
    fn a_number_can_be_applied_to_a_structure_to_pick_an_element() {
        assert_eq!(eval("<1 '(1 2 3)>"), "1");
        assert_eq!(eval("<2 '[1 2 3]>"), "2");
        assert_eq!(eval("<3 \"abc\">"), "!\\c");
        assert_eq!(eval("<SET N 2> <.N '(5 6)>"), "6");
        assert_eq!(fail("<3 '(1 2)>"), out_of_range("NTH"));
    }

    #[test]
    fn a_number_applied_with_a_value_replaces_an_element() {
        assert_eq!(eval("<SET L '(1 2 3)> <1 .L 7>"), "(7 2 3)");
        assert_eq!(eval("<SET L '(1 2 3)> <1 .L 7> .L"), "(7 2 3)");
    }

    #[test]
    fn a_number_needs_a_structure_to_be_applied_to() {
        assert!(matches!(fail("<1>"), ErrorKind::WrongArgCount { .. }));
        assert!(matches!(
            fail("<1 5>"),
            ErrorKind::WrongType { builtin: "NTH", .. }
        ));
    }

    #[test]
    fn rest_drops_elements_from_the_front() {
        assert_eq!(eval("<REST '(1 2 3)>"), "(2 3)");
        assert_eq!(eval("<REST '(1 2 3) 2>"), "(3)");
        assert_eq!(eval("<REST '[1 2 3]>"), "[2 3]");
        assert_eq!(eval("<REST \"abc\" 2>"), "\"c\"");
        assert_eq!(eval("<REST '(1 2) 2>"), "()");
        assert_eq!(eval("<REST '(1 2) 0>"), "(1 2)");
    }

    #[test]
    fn the_rest_of_any_kind_of_list_is_a_plain_list() {
        assert_eq!(eval("<REST '<A B C>>"), "(B C)");
        assert_eq!(eval("<TYPE <REST '<A B C>>>"), "LIST");
    }

    #[test]
    fn rest_past_the_end_is_an_error() {
        assert_eq!(fail("<REST '(1 2) 3>"), out_of_range("REST"));
        assert_eq!(fail("<REST '()>"), out_of_range("REST"));
    }

    /// ZILF treats a negative count as zero. This doesn't.
    #[test]
    fn rest_by_a_negative_count_is_an_error() {
        assert_eq!(fail("<REST '(1 2 3) -1>"), out_of_range("REST"));
    }

    #[test]
    fn the_rest_of_a_structure_shares_storage_with_it() {
        assert_eq!(eval("<SET L '(1 2 3)> <==? .L <REST .L 0>>"), "T");
        assert_eq!(eval("<SET L '(1 2 3)> <==? <REST .L> <REST .L>>"), "T");
        assert_eq!(eval("<SET V '[1 2 3]> <PUT <REST .V> 1 9> .V"), "[1 9 3]");
        assert_eq!(eval("<=? '[2 3] <REST '[1 2 3]>>"), "T");
    }

    /// ZILF says two rests of one vector aren't the same object. They are in
    /// MDL, and they are here.
    #[test]
    fn two_rests_of_one_vector_are_the_same_object() {
        assert_eq!(eval("<SET V '[1 2 3]> <==? <REST .V> <REST .V>>"), "T");
    }

    #[test]
    fn put_replaces_an_element_in_place() {
        assert_eq!(eval("<SET L '(1 2 3)> <PUT .L 2 9>"), "(1 9 3)");
        assert_eq!(eval("<SET L '(1 2 3)> <PUT .L 2 9> .L"), "(1 9 3)");
        assert_eq!(eval("<SET V '[1 2 3]> <PUT .V 1 9> .V"), "[9 2 3]");
        assert_eq!(eval("<SET F '<A B>> <PUT .F 1 C>"), "<C B>");
    }

    /// Strings can be changed in place too, as they can in ZILF.
    #[test]
    fn put_changes_a_character_of_a_string() {
        assert_eq!(eval("<SET S \"abc\"> <PUT .S 2 !\\x> .S"), "\"axc\"");
        assert!(matches!(
            fail("<PUT \"abc\" 1 5>"),
            ErrorKind::WrongType {
                builtin: "PUT",
                index: 3,
                ..
            }
        ));
    }

    #[test]
    fn put_past_the_end_is_an_error() {
        assert_eq!(fail("<PUT '(1 2) 3 9>"), out_of_range("PUT"));
        assert!(matches!(
            fail("<PUT '(1 2) 1>"),
            ErrorKind::WrongArgCount { builtin: "PUT", .. }
        ));
        assert!(matches!(
            fail("<PUT 5 1 1>"),
            ErrorKind::WrongType {
                builtin: "PUT",
                index: 1,
                ..
            }
        ));
    }

    #[test]
    fn putrest_replaces_the_tail_of_a_list_in_place() {
        assert_eq!(eval("<SET L '(1 2 3)> <PUTREST .L '(8 9)>"), "(1 8 9)");
        assert_eq!(eval("<SET L '(1 2 3)> <PUTREST .L '(8 9)> .L"), "(1 8 9)");
        assert_eq!(
            eval("<SET L '(1 2)> <SET T '(8 9)> <PUTREST .L .T> <PUT .T 1 0> .L"),
            "(1 0 9)"
        );
    }

    #[test]
    fn putrest_needs_a_list_with_something_in_it() {
        assert_eq!(fail("<PUTREST '() '(1)>"), out_of_range("PUTREST"));
        assert!(matches!(
            fail("<PUTREST '(1) '[1]>"),
            ErrorKind::WrongType {
                builtin: "PUTREST",
                index: 2,
                ..
            }
        ));
        assert!(matches!(
            fail("<PUTREST '[1] '(1)>"),
            ErrorKind::WrongType {
                builtin: "PUTREST",
                index: 1,
                ..
            }
        ));
    }

    #[test]
    fn back_and_top_undo_a_rest() {
        assert_eq!(eval("<SET R <REST '[1 2 3] 2>> <BACK .R>"), "[2 3]");
        assert_eq!(eval("<SET R <REST '[1 2 3] 2>> <BACK .R 2>"), "[1 2 3]");
        assert_eq!(eval("<SET R <REST '[1 2 3] 2>> <TOP .R>"), "[1 2 3]");
        assert_eq!(eval("<TOP <REST \"abc\" 2>>"), "\"abc\"");
        assert_eq!(eval("<BACK <REST \"abc\" 2>>"), "\"bc\"");
    }

    /// ZILF crashes on the first of these.
    #[test]
    fn back_only_goes_as_far_as_the_start() {
        assert_eq!(fail("<BACK '[1 2]>"), out_of_range("BACK"));
        assert!(matches!(
            fail("<BACK <REST '(1 2)>>"),
            ErrorKind::WrongType {
                builtin: "BACK",
                ..
            }
        ));
    }

    #[test]
    fn length_counts_elements() {
        assert_eq!(eval("<LENGTH '(1 2 3)>"), "3");
        assert_eq!(eval("<LENGTH \"abc\">"), "3");
        assert_eq!(eval("<LENGTH '[]>"), "0");
        assert_eq!(eval("<LENGTH '<A>>"), "1");
        assert_eq!(eval("<LENGTH <REST '[1 2 3]>>"), "2");
        assert!(matches!(
            fail("<LENGTH 5>"),
            ErrorKind::WrongType {
                builtin: "LENGTH",
                ..
            }
        ));
    }

    #[test]
    fn length_with_a_limit_is_false_when_the_structure_is_longer() {
        assert_eq!(eval("<LENGTH? '(1 2 3) 2>"), "#FALSE ()");
        assert_eq!(eval("<LENGTH? '(1 2 3) 3>"), "3");
        assert_eq!(eval("<LENGTH? '(1 2 3) 4>"), "3");
    }

    #[test]
    fn empty_asks_whether_a_structure_has_nothing_in_it() {
        assert_eq!(eval("<EMPTY? '()>"), "T");
        assert_eq!(eval("<EMPTY? '(1)>"), "#FALSE ()");
        assert_eq!(eval("<EMPTY? \"\">"), "T");
        assert_eq!(eval("<EMPTY? '[]>"), "T");
        assert_eq!(eval("<EMPTY? <REST '[1]>>"), "T");
    }

    #[test]
    fn cons_puts_an_element_in_front_of_a_list() {
        assert_eq!(eval("<CONS 1 '(2 3)>"), "(1 2 3)");
        assert_eq!(eval("<SET L '(2 3)> <==? <REST <CONS 1 .L>> .L>"), "T");
        assert!(matches!(
            fail("<CONS 1 '[2]>"),
            ErrorKind::WrongType {
                builtin: "CONS",
                index: 2,
                ..
            }
        ));
        assert!(matches!(
            fail("<CONS 1 '<A>>"),
            ErrorKind::WrongType {
                builtin: "CONS",
                index: 2,
                ..
            }
        ));
    }

    #[test]
    fn form_builds_a_form_without_evaluating_it() {
        assert_eq!(eval("<FORM + 1 2>"), "<+ 1 2>");
        assert_eq!(eval("<FORM>"), "<>");
        assert_eq!(eval("<TYPE <FORM A>>"), "FORM");
        assert_eq!(eval("<EVAL <FORM + 1 2>>"), "3");
    }

    #[test]
    fn string_joins_strings_and_characters() {
        assert_eq!(eval("<STRING \"ab\" !\\c \"de\">"), "\"abcde\"");
        assert_eq!(eval("<STRING>"), "\"\"");
        assert!(matches!(
            fail("<STRING \"ab\" 5>"),
            ErrorKind::WrongType {
                builtin: "STRING",
                index: 2,
                ..
            }
        ));
    }

    #[test]
    fn a_string_built_from_another_is_a_separate_string() {
        assert_eq!(
            eval("<SET A \"abc\"> <SET B <STRING .A>> <PUT .B 1 !\\x> .A"),
            "\"abc\""
        );
    }

    #[test]
    fn structures_can_be_made_at_a_given_size() {
        assert_eq!(eval("<ILIST 3 0>"), "(0 0 0)");
        assert_eq!(eval("<ILIST 2>"), "(#FALSE () #FALSE ())");
        assert_eq!(eval("<IVECTOR 2 'X>"), "[X X]");
        assert_eq!(eval("<IVECTOR 2>"), "[#FALSE () #FALSE ()]");
        assert_eq!(eval("<ISTRING 3 !\\z>"), "\"zzz\"");
        assert_eq!(eval("<ISTRING 2>"), "\"  \"");
        assert_eq!(eval("<ILIST 0 5>"), "()");
    }

    #[test]
    fn the_fill_expression_is_evaluated_for_each_element() {
        assert_eq!(eval("<SET N 0> <ILIST 3 '<SET N <+ .N 1>>>"), "(1 2 3)");
    }

    #[test]
    fn memq_finds_the_very_same_object() {
        assert_eq!(eval("<MEMQ 2 '(1 2 3)>"), "(2 3)");
        assert_eq!(eval("<MEMQ 5 '(1 2 3)>"), "#FALSE ()");
        assert_eq!(eval("<MEMQ 2 '[1 2 3]>"), "[2 3]");
        assert_eq!(eval("<MEMQ !\\b \"abc\">"), "\"bc\"");
        assert_eq!(eval("<MEMQ '(1) '((1))>"), "#FALSE ()");
        assert_eq!(eval("<SET L '(1 2 3)> <==? <MEMQ 2 .L> <REST .L>>"), "T");
    }

    #[test]
    fn member_finds_something_equal() {
        assert_eq!(eval("<MEMBER '(1) '((1) 2)>"), "((1) 2)");
        assert_eq!(eval("<MEMBER 5 '(1)>"), "#FALSE ()");
    }

    #[test]
    fn member_finds_a_string_inside_a_string() {
        assert_eq!(eval("<MEMBER \"bc\" \"abcd\">"), "\"bcd\"");
        assert_eq!(eval("<MEMBER \"x\" \"abcd\">"), "#FALSE ()");
    }

    #[test]
    fn substruc_copies_part_of_a_structure() {
        assert_eq!(eval("<SUBSTRUC '(1 2 3 4) 1 2>"), "(2 3)");
        assert_eq!(eval("<SUBSTRUC \"abcd\" 2>"), "\"cd\"");
        assert_eq!(eval("<SUBSTRUC '[1 2 3]>"), "[1 2 3]");
        assert_eq!(eval("<SUBSTRUC '(1 2 3) 0 2>"), "(1 2)");
        assert_eq!(eval("<SET L '(1 2)> <==? .L <SUBSTRUC .L>>"), "#FALSE ()");
        assert_eq!(fail("<SUBSTRUC '(1 2) 1 5>"), out_of_range("SUBSTRUC"));
        assert_eq!(fail("<SUBSTRUC '(1 2) 3>"), out_of_range("SUBSTRUC"));
    }
}
