//! Blocks, loops, and mapping: `PROG`, `REPEAT`, `BIND`, `MAPF`, `MAPR`, and
//! the ways of getting out of them early.

use super::error::{Cause, Control, ErrorKind, Unwind};
use super::function::{Args, Body, Params};
use super::value::{Data, FrameId, List, MdlString, MdlVector, Value};
use super::{EvalResult, Interp};

/// `<PROG (locals) body...>` evaluates its body once, with its own locals.
pub(super) fn prog(interp: &mut Interp, args: &List) -> EvalResult {
    block(interp, args, Body::Prog)
}

/// `<REPEAT (locals) body...>` evaluates its body over and over until a
/// `RETURN` gets it out.
pub(super) fn repeat(interp: &mut Interp, args: &List) -> EvalResult {
    block(interp, args, Body::Repeat)
}

/// `<BIND (locals) body...>` is a `PROG` that a plain `RETURN` or `AGAIN`
/// passes straight through.
pub(super) fn bind(interp: &mut Interp, args: &List) -> EvalResult {
    block(interp, args, Body::Bind)
}

fn block(interp: &mut Interp, args: &List, kind: Body) -> EvalResult {
    let expected = "a list of locals and at least 1 expression";

    // An atom ahead of the locals gets the block's activation.
    let mut rest = args.clone();
    let activation = rest.first().as_ref().and_then(Value::as_atom);
    if activation.is_some() {
        rest = rest.rest();
    }

    let Some((locals, span)) = rest.cells().next() else {
        return Err(interp.wrong_count(expected, args.len()).into());
    };
    let Some(locals) = locals.as_list() else {
        let kind = ErrorKind::WrongType {
            builtin: interp.calling,
            index: if activation.is_some() { 2 } else { 1 },
            expected: "a LIST",
            found: interp.type_name(&locals),
        };
        return Err(interp.error_at(kind, span).into());
    };
    let body = rest.rest();
    if body.is_empty() {
        return Err(interp.wrong_count(expected, args.len()).into());
    }
    let params = Params::parse(interp, locals, true)?;

    let base = interp.locals.len();
    let frame = interp.new_frame();
    let result = interp.bind_locals(&params.aux).and_then(|()| {
        if let Some(atom) = activation {
            interp.bind(atom, Some(Value::activation(frame)));
        }
        interp.run_body(&body, frame, kind)
    });
    interp.locals.truncate(base);
    result
}

/// `<RETURN value activation>` leaves a `PROG` or `REPEAT` with a value.
/// The value defaults to true. Given an activation, it leaves whatever that
/// activation belongs to, which can be a function.
pub(super) fn ret(interp: &mut Interp, args: &[Value]) -> EvalResult {
    if args.len() > 2 {
        return Err(interp.wrong_count("at most 2 arguments", args.len()).into());
    }
    let value = args.first().cloned().unwrap_or_else(Value::truth);
    let target = activation_arg(interp, args, 1)?;
    Err(interp.unwind(Control::Return { value, target }))
}

/// `<AGAIN activation>` starts a `PROG` or `REPEAT` over from the top,
/// leaving its locals as they are.
pub(super) fn again(interp: &mut Interp, args: &[Value]) -> EvalResult {
    if args.len() > 1 {
        return Err(interp.wrong_count("at most 1 argument", args.len()).into());
    }
    let target = activation_arg(interp, args, 0)?;
    Err(interp.unwind(Control::Again { target }))
}

fn activation_arg(
    interp: &Interp,
    args: &[Value],
    index: usize,
) -> Result<Option<FrameId>, Unwind> {
    match args.get(index).map(Value::data) {
        None => Ok(None),
        Some(Data::Frame(frame)) => Ok(Some(*frame)),
        Some(_) => Err(interp.wrong_type(args, index, "an ACTIVATION").into()),
    }
}

impl Interp {
    /// Something on its way out to whatever catches it, marked with where it
    /// started in case nothing does.
    fn unwind(&self, kind: Control) -> Unwind {
        Unwind::control(kind, self.span)
    }
}

/// A position in a structure that `MAPF` or `MAPR` is stepping through.
enum Cursor {
    List(List),
    Vector(MdlVector),
    String(MdlString),
}

impl Cursor {
    fn new(value: &Value) -> Option<Cursor> {
        match value.data() {
            Data::List(list) => Some(Cursor::List(list.clone())),
            Data::Vector(vector) => Some(Cursor::Vector(vector.clone())),
            Data::String(text) => Some(Cursor::String(text.clone())),
            _ => None,
        }
    }

    /// Steps forward, returning the element stepped over or, for `MAPR`,
    /// the structure from that element on.
    fn step(&mut self, rests: bool) -> Option<Value> {
        match self {
            Cursor::List(list) => {
                let first = list.first()?;
                let item = if rests {
                    Value::list(list.clone())
                } else {
                    first
                };
                *list = list.rest();
                Some(item)
            }
            Cursor::Vector(vector) => {
                let first = vector.first()?;
                let item = if rests {
                    Value::from_vector(vector.clone())
                } else {
                    first
                };
                *vector = vector.rest();
                Some(item)
            }
            Cursor::String(text) => {
                let first = text.first()?;
                let item = if rests {
                    Value::from_string(text.clone())
                } else {
                    Value::character(first)
                };
                *text = text.rest();
                Some(item)
            }
        }
    }
}

/// `<MAPF final loop structures...>` applies `loop` to the first elements of
/// the structures, then the second elements, and so on until one structure
/// runs out. Then it applies `final` to everything `loop` returned. If
/// `final` is false, the result is the last thing `loop` returned.
pub(super) fn mapf(interp: &mut Interp, args: &[Value]) -> EvalResult {
    map(interp, args, false)
}

/// `MAPR` is `MAPF`, except `loop` gets the rest of each structure from the
/// current element on, not the element alone.
pub(super) fn mapr(interp: &mut Interp, args: &[Value]) -> EvalResult {
    map(interp, args, true)
}

fn map(interp: &mut Interp, args: &[Value], rests: bool) -> EvalResult {
    let [finish, each, structures @ ..] = args else {
        let expected = "a final function, a loop function, and any number of structures";
        return Err(interp.wrong_count(expected, args.len()).into());
    };

    let mut cursors = Vec::with_capacity(structures.len());
    for (index, structure) in structures.iter().enumerate() {
        let Some(cursor) = Cursor::new(structure) else {
            return Err(interp.wrong_type(args, index + 2, "a structure").into());
        };
        cursors.push(cursor);
    }

    // With no structures at all, this goes around until the loop function
    // says to stop.
    let mut results = Vec::new();
    'mapping: loop {
        let mut items = Vec::with_capacity(cursors.len());
        for cursor in &mut cursors {
            match cursor.step(rests) {
                Some(item) => items.push(item),
                None => break 'mapping,
            }
        }

        match interp.apply(each, Args::evaluated(items), None) {
            Ok(value) => results.push(value),
            Err(unwind) => match unwind.into_cause() {
                Cause::Control { kind, span } => match kind {
                    Control::MapRet(values) => results.extend(values),
                    Control::MapStop(values) => {
                        results.extend(values);
                        break;
                    }
                    Control::MapLeave(value) => return Ok(value),
                    kind => return Err(Unwind::control(kind, span)),
                },
                Cause::Error(error) => return Err(error.into()),
            },
        }
    }

    if finish.is_true() {
        interp.apply(finish, Args::evaluated(results), None)
    } else {
        Ok(results.pop().unwrap_or_else(Value::falsy))
    }
}

/// `<MAPRET values...>` gives the enclosing `MAPF` any number of results for
/// this element, including none.
pub(super) fn mapret(interp: &mut Interp, args: &[Value]) -> EvalResult {
    Err(interp.unwind(Control::MapRet(args.to_vec())))
}

/// `<MAPSTOP values...>` is `MAPRET`, and then the mapping stops.
pub(super) fn mapstop(interp: &mut Interp, args: &[Value]) -> EvalResult {
    Err(interp.unwind(Control::MapStop(args.to_vec())))
}

/// `<MAPLEAVE value>` stops the enclosing `MAPF` at once and makes `value`
/// its result. The value defaults to true.
pub(super) fn mapleave(interp: &mut Interp, args: &[Value]) -> EvalResult {
    if args.len() > 1 {
        return Err(interp.wrong_count("at most 1 argument", args.len()).into());
    }
    let value = args.first().cloned().unwrap_or_else(Value::truth);
    Err(interp.unwind(Control::MapLeave(value)))
}

#[cfg(test)]
mod tests {
    use super::super::ErrorKind;
    use super::super::testing::{eval, fail, fail_span};

    #[test]
    fn prog_evaluates_its_body_and_returns_the_last_value() {
        assert_eq!(eval("<PROG () 1 2>"), "2");
    }

    #[test]
    fn prog_has_its_own_locals() {
        assert_eq!(eval("<PROG (X (Y 2)) <SET X 1> (.X .Y)>"), "(1 2)");
        assert_eq!(eval("<PROG (X) <ASSIGNED? X>>"), "#FALSE ()");
        assert_eq!(eval("<PROG ((X 1)) .X> <ASSIGNED? X>"), "#FALSE ()");
        assert_eq!(eval("<PROG (X) <SET X 1> <PROG (X) <SET X 2>> .X>"), "1");
        assert_eq!(eval("<PROG ((X 1) (Y <+ .X 1>)) .Y>"), "2");
    }

    /// This is ZILF's behavior: a local that didn't exist before the block
    /// doesn't exist after it.
    #[test]
    fn a_local_first_set_inside_a_block_goes_away_with_it() {
        assert_eq!(eval("<PROG () <SET Q 1>> <ASSIGNED? Q>"), "#FALSE ()");
    }

    #[test]
    fn return_leaves_a_prog_early() {
        assert_eq!(eval("<PROG () <RETURN 5> 6>"), "5");
        assert_eq!(eval("<PROG () <RETURN> 6>"), "T");
        assert_eq!(eval("<PROG () (1 <RETURN 3>) 5>"), "3");
        assert_eq!(eval("<PROG () '<RETURN 1> 2>"), "2");
    }

    #[test]
    fn again_starts_a_prog_over_without_resetting_its_locals() {
        assert_eq!(
            eval("<PROG ((N 0)) <SET N <+ .N 1>> <COND (<L? .N 3> <AGAIN>)> .N>"),
            "3"
        );
    }

    #[test]
    fn repeat_goes_around_until_something_returns() {
        assert_eq!(
            eval("<REPEAT ((N 0)) <SET N <+ .N 1>> <COND (<G? .N 4> <RETURN .N>)>>"),
            "5"
        );
        assert_eq!(eval("<REPEAT () <RETURN>>"), "T");
    }

    /// ZILF gives 1 for this, which looks like a bug. The MDL manual says
    /// `AGAIN` starts the body over with the locals as they are, which makes
    /// it 3.
    #[test]
    fn again_in_a_repeat_keeps_the_locals_too() {
        assert_eq!(
            eval(
                "<REPEAT ((N 0)) <SET N <+ .N 1>> \
                 <COND (<L? .N 3> <AGAIN>)> <RETURN .N>>"
            ),
            "3"
        );
    }

    #[test]
    fn a_block_can_name_its_activation() {
        assert_eq!(eval("<PROG A () <TYPE .A>>"), "ACTIVATION");
        assert_eq!(eval("<PROG A () <PROG () <RETURN 1 .A> 2> 3>"), "1");
        assert_eq!(eval("<PROG A () <PROG () <RETURN 1> 2> 3>"), "3");
        assert_eq!(
            eval(
                "<PROG A ((N 0)) <SET N <+ .N 1>> \
                 <PROG () <COND (<L? .N 3> <AGAIN .A>)>> .N>"
            ),
            "3"
        );
    }

    #[test]
    fn a_plain_return_passes_through_a_bind() {
        assert_eq!(eval("<BIND ((X 1)) .X>"), "1");
        assert_eq!(eval("<PROG () <BIND () <RETURN 1> 2> 3>"), "1");
        assert_eq!(eval("<BIND A () <RETURN 1 .A> 2>"), "1");
        assert_eq!(
            fail("<BIND () <RETURN 1> 2>"),
            ErrorKind::NoEnclosingProg { builtin: "RETURN" }
        );
    }

    #[test]
    fn return_and_again_need_something_to_return_from() {
        assert_eq!(
            fail("<RETURN 5>"),
            ErrorKind::NoEnclosingProg { builtin: "RETURN" }
        );
        assert_eq!(
            fail("<AGAIN>"),
            ErrorKind::NoEnclosingProg { builtin: "AGAIN" }
        );
        assert_eq!(fail_span("(1 <RETURN 5>)"), (3, 13));
    }

    /// In MDL a plain `RETURN` would find the `PROG` around the call. ZILF
    /// stops it at the function, so that's what happens here.
    #[test]
    fn a_plain_return_does_not_get_out_of_a_function() {
        assert_eq!(
            fail("<DEFINE F () <RETURN 5> 6> <F>"),
            ErrorKind::NoEnclosingProg { builtin: "RETURN" }
        );
        assert_eq!(
            fail("<DEFINE F () <RETURN 5> 6> <PROG () <F> 7>"),
            ErrorKind::NoEnclosingProg { builtin: "RETURN" }
        );
        assert_eq!(
            fail("<DEFINE F () <AGAIN> 6> <PROG () <F> 7>"),
            ErrorKind::NoEnclosingProg { builtin: "AGAIN" }
        );
        assert_eq!(eval("<DEFINE F () <PROG () <RETURN 1>> 2> <F>"), "2");
    }

    #[test]
    fn a_function_can_be_returned_from_through_its_activation() {
        assert_eq!(eval("<DEFINE F (A \"NAME\" N) <RETURN 7 .N> 8> <F 1>"), "7");
        assert_eq!(
            eval("<DEFINE F (A \"ACT\" N) <PROG () <RETURN 7 .N>> 8> <F 1>"),
            "7"
        );
        assert_eq!(
            eval(
                "<DEFINE F (X \"NAME\" N \"AUX\" (C 0)) <SET C <+ .C 1>> \
                 <COND (<L? .C 3> <AGAIN .N>)> .C> <F 1>"
            ),
            "3"
        );
    }

    #[test]
    fn an_activation_is_no_good_once_its_block_is_done() {
        assert_eq!(
            fail("<SET ACT <PROG A () .A>> <RETURN 1 .ACT>"),
            ErrorKind::StaleActivation { builtin: "RETURN" }
        );
        assert_eq!(
            fail("<SET ACT <PROG A () .A>> <PROG () <AGAIN .ACT>>"),
            ErrorKind::StaleActivation { builtin: "AGAIN" }
        );
    }

    #[test]
    fn return_and_again_check_their_arguments() {
        assert!(matches!(
            fail("<PROG () <RETURN 1 2>>"),
            ErrorKind::WrongType {
                builtin: "RETURN",
                index: 2,
                ..
            }
        ));
        assert!(matches!(
            fail("<PROG () <AGAIN 5>>"),
            ErrorKind::WrongType {
                builtin: "AGAIN",
                index: 1,
                ..
            }
        ));
    }

    #[test]
    fn a_block_needs_locals_and_a_body() {
        assert!(matches!(
            fail("<PROG ()>"),
            ErrorKind::WrongArgCount {
                builtin: "PROG",
                ..
            }
        ));
        assert!(matches!(
            fail("<REPEAT>"),
            ErrorKind::WrongArgCount {
                builtin: "REPEAT",
                ..
            }
        ));
        assert!(matches!(
            fail("<PROG 5 1>"),
            ErrorKind::WrongType {
                builtin: "PROG",
                index: 1,
                ..
            }
        ));
        assert!(matches!(
            fail("<BIND A 5 1>"),
            ErrorKind::WrongType {
                builtin: "BIND",
                index: 2,
                ..
            }
        ));
    }

    /// Unlike a function's parameter list, ZILF doesn't take `"AUX"` or
    /// `"NAME"` in the locals of a `PROG`.
    #[test]
    fn the_locals_of_a_block_are_only_atoms_and_pairs() {
        assert!(matches!(
            fail("<PROG (\"AUX\" (X 1)) .X>"),
            ErrorKind::BadParameters { .. }
        ));
        assert!(matches!(
            fail("<PROG ((X)) 1>"),
            ErrorKind::BadParameters { .. }
        ));
        assert!(matches!(
            fail("<PROG ((X 1 2)) 1>"),
            ErrorKind::BadParameters { .. }
        ));
    }

    #[test]
    fn a_return_while_setting_up_locals_belongs_to_the_block_outside() {
        assert_eq!(
            fail("<PROG ((X <RETURN 3>)) 5>"),
            ErrorKind::NoEnclosingProg { builtin: "RETURN" }
        );
        assert_eq!(eval("<PROG () <PROG ((X <RETURN 3>)) 5> 6>"), "3");
    }

    #[test]
    fn locals_are_put_back_however_a_block_is_left() {
        assert_eq!(
            eval("<SET X 1> <PROG A () <PROG ((X 2)) <RETURN 0 .A>>> .X"),
            "1"
        );
        assert_eq!(
            eval("<SET X 1> <MAPF <> <FUNCTION (X) <MAPLEAVE>> '(5)> .X"),
            "1"
        );
    }

    #[test]
    fn mapf_applies_a_function_to_each_element() {
        assert_eq!(
            eval("<MAPF ,LIST <FUNCTION (X) <+ .X 1>> '(1 2 3)>"),
            "(2 3 4)"
        );
        assert_eq!(eval("<MAPF ,VECTOR ,+ '(1 2) '(3 4)>"), "[4 6]");
        assert_eq!(eval("<MAPF ,LIST ,QUOTE '(A <B>)>"), "(A <B>)");
        assert_eq!(eval("<MAPF ,LIST <FUNCTION ('X) .X> '(A <B>)>"), "(A <B>)");
    }

    #[test]
    fn mapping_stops_when_the_shortest_structure_runs_out() {
        assert_eq!(
            eval("<MAPF ,+ <FUNCTION (X Y) <* .X .Y>> '(1 2 3) '[4 5]>"),
            "14"
        );
    }

    #[test]
    fn without_a_final_function_the_result_is_the_last_value() {
        assert_eq!(eval("<MAPF <> <FUNCTION (X) <+ .X 1>> '(1 2 3)>"), "4");
        assert_eq!(eval("<MAPF <> <FUNCTION (X) .X> '()>"), "#FALSE ()");
    }

    #[test]
    fn the_final_function_can_be_one_written_in_mdl() {
        assert_eq!(
            eval("<MAPF <FUNCTION (\"TUPLE\" T) .T> <FUNCTION (X) .X> '(1 2)>"),
            "(1 2)"
        );
    }

    #[test]
    fn mapr_hands_over_the_rest_of_each_structure() {
        assert_eq!(
            eval("<MAPR ,LIST <FUNCTION (X) .X> '(1 2 3)>"),
            "((1 2 3) (2 3) (3))"
        );
        assert_eq!(eval("<MAPR ,LIST <FUNCTION (X) .X> '[1 2]>"), "([1 2] [2])");
        assert_eq!(
            eval("<MAPR <> <FUNCTION (X Y) (.X .Y)> '(1 2) '(3)>"),
            "((1 2) (3))"
        );
    }

    #[test]
    fn a_string_maps_as_its_characters() {
        assert_eq!(eval("<MAPF ,LIST <FUNCTION (X) .X> \"ab\">"), "(!\\a !\\b)");
        assert_eq!(
            eval("<MAPR ,LIST <FUNCTION (X) .X> \"ab\">"),
            "(\"ab\" \"b\")"
        );
    }

    #[test]
    fn mapret_gives_any_number_of_results_for_one_element() {
        assert_eq!(
            eval(
                "<MAPF ,LIST <FUNCTION (X) <COND (<==? .X 2> <MAPRET>) \
                 (<==? .X 3> <MAPRET 7 8>) (T .X)>> '(1 2 3 4)>"
            ),
            "(1 7 8 4)"
        );
        assert_eq!(
            eval("<MAPF <> <FUNCTION (X) <COND (<==? .X 2> <MAPRET 7 8>) (T .X)>> '(1 2)>"),
            "8"
        );
    }

    #[test]
    fn mapstop_gives_its_results_and_ends_the_mapping() {
        assert_eq!(
            eval(
                "<MAPF ,LIST <FUNCTION (X) <COND (<==? .X 3> <MAPSTOP 9 9>) (T .X)>> \
                 '(1 2 3 4)>"
            ),
            "(1 2 9 9)"
        );
        assert_eq!(eval("<MAPF ,LIST <FUNCTION (X) <MAPSTOP>> '(1 2)>"), "()");
        assert_eq!(
            eval("<MAPF <> <FUNCTION (X) <MAPSTOP>> '(1 2)>"),
            "#FALSE ()"
        );
    }

    #[test]
    fn mapleave_ends_the_mapping_with_a_value_of_its_own() {
        assert_eq!(
            eval("<MAPF ,LIST <FUNCTION (X) <COND (<==? .X 3> <MAPLEAVE 9>) (T .X)>> '(1 2 3)>"),
            "9"
        );
        assert_eq!(eval("<MAPF ,LIST <FUNCTION (X) <MAPLEAVE>> '(1 2)>"), "T");
    }

    #[test]
    fn the_map_escapes_belong_to_the_innermost_mapping() {
        assert_eq!(
            eval(
                "<MAPF ,LIST <FUNCTION (X) \
                 <MAPF <> <FUNCTION (Y) <MAPLEAVE .Y>> '(8 9)>> '(1 2)>"
            ),
            "(8 8)"
        );
    }

    #[test]
    fn the_map_escapes_work_from_inside_a_function_the_loop_calls() {
        assert_eq!(
            eval("<DEFINE M () <MAPRET 1 2>> <MAPF ,LIST <FUNCTION (X) <M>> '(1 2)>"),
            "(1 2 1 2)"
        );
    }

    #[test]
    fn with_no_structures_mapping_goes_until_told_to_stop() {
        assert_eq!(
            eval(
                "<SET N 0> <MAPF ,LIST <FUNCTION () <SET N <+ .N 1>> \
                 <COND (<G? .N 3> <MAPSTOP>)> .N>>"
            ),
            "(1 2 3)"
        );
    }

    #[test]
    fn the_map_escapes_need_a_mapping_around_them() {
        assert_eq!(
            fail("<MAPRET 1>"),
            ErrorKind::NoEnclosingMap { builtin: "MAPRET" }
        );
        assert_eq!(
            fail("<MAPSTOP>"),
            ErrorKind::NoEnclosingMap { builtin: "MAPSTOP" }
        );
        assert_eq!(
            fail("<PROG () <MAPLEAVE 3>>"),
            ErrorKind::NoEnclosingMap {
                builtin: "MAPLEAVE"
            }
        );
    }

    #[test]
    fn mapping_needs_structures_to_map_over() {
        assert!(matches!(
            fail("<MAPF ,LIST <FUNCTION (X) .X> 5>"),
            ErrorKind::WrongType {
                builtin: "MAPF",
                index: 3,
                ..
            }
        ));
        assert!(matches!(
            fail("<MAPR ,LIST>"),
            ErrorKind::WrongArgCount {
                builtin: "MAPR",
                ..
            }
        ));
    }

    /// A built-in isn't a function call as far as `RETURN` is concerned, so
    /// this gets out of the `PROG`. With a `FUNCTION` in the middle it
    /// wouldn't.
    #[test]
    fn a_return_applied_directly_by_mapf_leaves_the_prog_around_it() {
        assert_eq!(eval("<PROG () <MAPF <> ,RETURN '(1 2)> 5>"), "1");
        assert_eq!(
            fail("<PROG () <MAPF <> <FUNCTION (X) <RETURN .X>> '(1 2)> 5>"),
            ErrorKind::NoEnclosingProg { builtin: "RETURN" }
        );
    }
}
