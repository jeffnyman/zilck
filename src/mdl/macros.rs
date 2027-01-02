//! Macros: functions whose result is evaluated again.
//!
//! A macro holds a function. Calling the macro applies that function to the
//! arguments, which gives the expansion: what the call stands for. Then the
//! expansion is evaluated, and that's the value of the call.
//!
//! Arguments reach a macro the way they reach any function, so they're
//! evaluated first unless the parameter is quoted. A macro that wants to see
//! its arguments as they were written says so with `'X` or `"ARGS"`.

use super::atom::{AtomId, known};
use super::error::ErrorKind;
use super::function::{self, Args};
use super::value::{Data, List, Value};
use super::{EvalResult, Interp};

impl Interp {
    /// Calls a macro: works out the expansion and evaluates it.
    pub(super) fn apply_macro(
        &mut self,
        parts: &List,
        args: Args,
        name: Option<AtomId>,
    ) -> EvalResult {
        let expansion = self.expand_macro(parts, args, name)?;
        self.eval_inner(&expansion)
    }

    /// Works out what a call to a macro stands for, without evaluating it.
    ///
    /// An expansion that's a `SPLICE` comes back marked to be spliced into
    /// whatever the call was sitting in. Its elements are the values to
    /// splice, and evaluating it changes nothing, so a caller can evaluate
    /// any expansion without asking which kind it has.
    fn expand_macro(&mut self, parts: &List, args: Args, name: Option<AtomId>) -> EvalResult {
        let Some(function) = parts.first() else {
            return Err(self.error(ErrorKind::BadMacro).into());
        };
        let expansion = self.apply(&function, args, name)?;
        match expansion.data() {
            Data::List(elements) if expansion.ty() == known::SPLICE => {
                Ok(Value::splicing(elements.clone()))
            }
            _ => Ok(expansion),
        }
    }

    /// If this is a form that calls a macro, returns the macro's parts, the
    /// arguments as written, and the atom the macro was called through.
    fn macro_call(&self, value: &Value) -> Option<(List, List, Option<AtomId>)> {
        let Data::List(form) = value.data() else {
            return None;
        };
        if value.ty() != known::FORM {
            return None;
        }
        let head = form.first()?;
        let name = head.as_atom();
        let applicable = match name {
            Some(atom) => self.global(atom).or_else(|| self.local(atom))?,
            None => head,
        };
        match applicable.data() {
            Data::List(parts) if applicable.ty() == known::MACRO => {
                Some((parts.clone(), form.rest(), name))
            }
            _ => None,
        }
    }
}

/// `<DEFMAC name (params) body...>` makes a macro and gives it to an atom as
/// its global value.
pub(super) fn defmac(interp: &mut Interp, args: &List) -> EvalResult {
    function::define_as(interp, args, |function| {
        Value::macro_of(Value::function(function))
    })
}

/// `<EXPAND value>` expands a call to a macro without evaluating what comes
/// out, and keeps going for as long as what comes out is another call to a
/// macro. Anything that isn't a call to a macro is just evaluated.
pub(super) fn expand(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let mut value = args[0].clone();
    let mut expanded = false;
    while let Some((parts, written, name)) = interp.macro_call(&value) {
        value = interp.expand_macro(&parts, Args::unevaluated(written), name)?;
        expanded = true;
    }
    if expanded {
        Ok(value)
    } else {
        interp.eval_inner(&value)
    }
}

#[cfg(test)]
mod tests {
    use super::super::ErrorKind;
    use super::super::testing::{eval, fail};

    #[test]
    fn defmac_gives_an_atom_a_macro() {
        assert_eq!(eval("<DEFMAC INC (X) <FORM + .X 1>>"), "INC");
        assert_eq!(eval("<DEFMAC INC (X) <FORM + .X 1>> <TYPE ,INC>"), "MACRO");
        assert_eq!(
            eval("<DEFMAC INC (X) <FORM + .X 1>> <PRIMTYPE ,INC>"),
            "LIST"
        );
    }

    #[test]
    fn a_macro_prints_as_a_list_holding_its_function() {
        assert_eq!(
            eval("<DEFMAC INC (X) <FORM + .X 1>> ,INC"),
            "#MACRO (#FUNCTION ((X) <FORM + .X 1>))"
        );
        assert_eq!(
            eval("<DEFMAC INC (X) <FORM + .X 1>> <1 ,INC>"),
            "#FUNCTION ((X) <FORM + .X 1>)"
        );
    }

    #[test]
    fn a_macro_can_be_written_out_directly() {
        assert_eq!(eval("<#MACRO (#FUNCTION ((X) <FORM + .X 1>)) 4>"), "5");
    }

    #[test]
    fn calling_a_macro_evaluates_what_it_expands_to() {
        assert_eq!(eval("<DEFMAC INC (X) <FORM + .X 1>> <INC 5>"), "6");
        assert_eq!(eval("<DEFMAC ANSWER () 42> <ANSWER>"), "42");
        assert_eq!(eval("<DEFMAC BOTH () '(<+ 1 2> 3)> <BOTH>"), "(3 3)");
    }

    #[test]
    fn an_expansion_that_calls_a_macro_is_expanded_in_turn() {
        assert_eq!(
            eval("<DEFMAC ANSWER () 42> <DEFMAC ASK () '<ANSWER>> <ASK>"),
            "42"
        );
    }

    #[test]
    fn macro_arguments_are_evaluated_unless_the_parameter_is_quoted() {
        // This is how ZILF does it. A macro that wants the argument as it
        // was written has to quote the parameter.
        assert_eq!(eval("<DEFMAC SEE (X) <FORM QUOTE .X>> <SEE <+ 1 2>>"), "3");
        assert_eq!(
            eval("<DEFMAC SEE ('X) <FORM QUOTE .X>> <SEE <+ 1 2>>"),
            "<+ 1 2>"
        );
        assert_eq!(
            eval("<DEFMAC SEE (\"ARGS\" A) <FORM QUOTE .A>> <SEE 1 <+ 1 2>>"),
            "(1 <+ 1 2>)"
        );
    }

    #[test]
    fn macros_take_optional_parameters_like_functions_do() {
        let define = "<DEFMAC ADD (X \"OPTIONAL\" (Y 5)) <FORM + .X .Y>>";
        assert_eq!(eval(&format!("{define} <ADD 1>")), "6");
        assert_eq!(eval(&format!("{define} <ADD 1 2>")), "3");
        assert_eq!(eval(&format!("{define} <ADD !'(1 2)>")), "3");
        assert_eq!(
            fail(&format!("{define} <ADD>")),
            ErrorKind::TooFewArguments {
                function: "ADD".into()
            }
        );
        assert_eq!(
            fail(&format!("{define} <ADD 1 2 3>")),
            ErrorKind::TooManyArguments {
                function: "ADD".into()
            }
        );
    }

    #[test]
    fn the_expansion_is_evaluated_after_the_parameters_are_gone() {
        assert_eq!(
            fail("<DEFMAC LATE (X) '<+ .X 1>> <LATE 5>"),
            ErrorKind::UnassignedLocal { name: "X".into() }
        );
    }

    #[test]
    fn a_macro_can_return_early_through_its_activation() {
        assert_eq!(
            eval("<DEFMAC EARLY (\"NAME\" A) <RETURN 5 .A> 6> <EARLY>"),
            "5"
        );
    }

    #[test]
    fn a_name_that_has_a_global_value_cant_become_a_macro() {
        for taken in ["<DEFMAC M () 1>", "<DEFINE M () 1>", "<SETG M 1>"] {
            assert_eq!(
                fail(&format!("{taken} <DEFMAC M () 2>")),
                ErrorKind::AlreadyDefined { name: "M".into() }
            );
        }
        assert_eq!(
            fail("<DEFMAC M () 1> <DEFINE M () 2>"),
            ErrorKind::AlreadyDefined { name: "M".into() }
        );
    }

    #[test]
    fn defmac_checks_what_its_given() {
        assert!(matches!(
            fail("<DEFMAC>"),
            ErrorKind::WrongArgCount {
                builtin: "DEFMAC",
                ..
            }
        ));
        assert!(matches!(
            fail("<DEFMAC M ()>"),
            ErrorKind::WrongArgCount {
                builtin: "DEFMAC",
                ..
            }
        ));
        assert!(matches!(
            fail("<DEFMAC \"M\" () 1>"),
            ErrorKind::WrongType {
                builtin: "DEFMAC",
                index: 1,
                ..
            }
        ));
        assert!(matches!(
            fail("<DEFMAC M (1) 1>"),
            ErrorKind::BadParameters { .. }
        ));
    }

    #[test]
    fn a_macro_can_be_applied_like_anything_else() {
        let define = "<DEFMAC ADD (X \"OPTIONAL\" (Y 5)) <FORM + .X .Y>>";
        assert_eq!(eval(&format!("{define} <APPLY ,ADD 1 2>")), "3");
        assert_eq!(
            eval(&format!("{define} <MAPF ,LIST ,ADD '(1 2) '(3 4)>")),
            "(4 6)"
        );
        assert_eq!(eval(&format!("{define} <APPLICABLE? ,ADD>")), "T");
    }

    #[test]
    fn a_macro_with_nothing_in_it_cant_be_called() {
        assert_eq!(fail("<#MACRO () 1>"), ErrorKind::BadMacro);
    }

    #[test]
    fn expand_stops_short_of_evaluating_the_expansion() {
        assert_eq!(
            eval("<SETG Y 10> <DEFMAC INC (X) <FORM + .X 1>> <EXPAND '<INC ,Y>>"),
            "<+ 10 1>"
        );
    }

    #[test]
    fn expand_keeps_going_while_the_expansion_calls_a_macro() {
        let define = "<DEFMAC INC (X) <FORM + .X 1>> <DEFMAC TWICE () '<INC 3>>";
        assert_eq!(eval(&format!("{define} <EXPAND '<TWICE>>")), "<+ 3 1>");
        assert_eq!(
            eval("<DEFMAC ANSWER () 42> <DEFMAC ASK () '<ANSWER>> <EXPAND '<ASK>>"),
            "42"
        );
    }

    #[test]
    fn expand_evaluates_anything_that_isnt_a_macro_call() {
        // ZILF does this, so `EXPAND` of an ordinary form is `EVAL`.
        assert_eq!(eval("<EXPAND '<+ 1 2>>"), "3");
        assert_eq!(eval("<EXPAND 5>"), "5");
        assert_eq!(eval("<EXPAND '(<+ 1 2>)>"), "(3)");
        assert_eq!(eval("<SET Q 9> <EXPAND '.Q>"), "9");
    }

    #[test]
    fn expand_takes_exactly_one_argument() {
        assert!(matches!(
            fail("<EXPAND>"),
            ErrorKind::WrongArgCount {
                builtin: "EXPAND",
                ..
            }
        ));
        assert!(matches!(
            fail("<EXPAND 1 2>"),
            ErrorKind::WrongArgCount {
                builtin: "EXPAND",
                ..
            }
        ));
    }

    const SPLICE: &str = "<DEFMAC SP () <CHTYPE (1 2 3) SPLICE>>";

    #[test]
    fn a_macro_that_returns_a_splice_has_it_spliced_in() {
        assert_eq!(eval(&format!("{SPLICE} (0 <SP> 4)")), "(0 1 2 3 4)");
        assert_eq!(eval(&format!("{SPLICE} [<SP> <SP>]")), "[1 2 3 1 2 3]");
        assert_eq!(eval(&format!("{SPLICE} <+ <SP>>")), "6");
        assert_eq!(eval(&format!("{SPLICE} <LIST <SP>>")), "(1 2 3)");
        assert_eq!(
            eval("<DEFMAC NONE () <CHTYPE () SPLICE>> (0 <NONE> 4)"),
            "(0 4)"
        );
    }

    #[test]
    fn a_spliced_macro_result_counts_as_several_arguments() {
        assert_eq!(
            fail(&format!("{SPLICE} <DEFINE ID (X) .X> <ID <SP>>")),
            ErrorKind::TooManyArguments {
                function: "ID".into()
            }
        );
    }

    #[test]
    fn the_elements_of_a_macros_splice_arent_evaluated_again() {
        // The macro's own body evaluates the list, and that's the only time.
        let define = "<DEFMAC SF () <CHTYPE (<+ 1 2> '<+ 3 4>) SPLICE>>";
        assert_eq!(eval(&format!("{define} (0 <SF> 4)")), "(0 3 <+ 3 4> 4)");
        assert_eq!(
            eval(&format!("{define} (0 <EXPAND '<SF>> 4)")),
            "(0 3 <+ 3 4> 4)"
        );
    }

    #[test]
    fn a_macros_splice_is_still_spliced_after_passing_through_other_things() {
        assert_eq!(
            eval(&format!("{SPLICE} (0 <PROG () <SP>> 4)")),
            "(0 1 2 3 4)"
        );
        assert_eq!(
            eval(&format!("{SPLICE} (0 <COND (T <SP>)> 4)")),
            "(0 1 2 3 4)"
        );
        assert_eq!(eval(&format!("{SPLICE} (0 <EVAL '<SP>> 4)")), "(0 1 2 3 4)");
        assert_eq!(eval(&format!("{SPLICE} (0 <APPLY ,SP> 4)")), "(0 1 2 3 4)");
        assert_eq!(
            eval(&format!("{SPLICE} <DEFMAC OUTER () '<SP>> (0 <OUTER> 4)")),
            "(0 1 2 3 4)"
        );
    }

    #[test]
    fn a_macros_splice_is_left_alone_where_nothing_is_being_collected() {
        assert_eq!(
            eval(&format!("{SPLICE} <MAPF ,LIST <FUNCTION (X) <SP>> '(1 2)>")),
            "(#SPLICE (1 2 3) #SPLICE (1 2 3))"
        );
        assert_eq!(eval(&format!("{SPLICE} <PROG () <SP>>")), "#SPLICE (1 2 3)");
        assert_eq!(eval(&format!("{SPLICE} '<SP>")), "<SP>");
    }

    #[test]
    fn a_splice_that_didnt_come_from_a_macro_is_an_ordinary_value() {
        assert_eq!(eval("(0 <CHTYPE (1 2) SPLICE> 4)"), "(0 #SPLICE (1 2) 4)");
        assert_eq!(
            eval("<DEFINE F () <CHTYPE (1 2) SPLICE>> (0 <F> 4)"),
            "(0 #SPLICE (1 2) 4)"
        );
        assert_eq!(eval("(0 #SPLICE (1 2) 4)"), "(0 #SPLICE (1 2) 4)");
    }

    #[test]
    fn a_read_macro_splices_any_splice_into_what_is_being_read() {
        assert_eq!(eval("'(0 %<CHTYPE (1 2) SPLICE> 4)"), "(0 1 2 4)");
        assert_eq!(eval("'[0 %<CHTYPE (1 2) SPLICE> 4]"), "[0 1 2 4]");
        assert_eq!(eval("'<0 %<CHTYPE (1 2) SPLICE> 4>"), "<0 1 2 4>");
        assert_eq!(eval(&format!("{SPLICE} '(0 %<SP> 4)")), "(0 1 2 3 4)");
        assert_eq!(eval("<+ %<CHTYPE (1 2) SPLICE>>"), "3");
    }

    #[test]
    fn what_a_read_macro_splices_in_isnt_evaluated_by_the_splicing() {
        assert_eq!(eval("'(0 %<CHTYPE '(<+ 1 2>) SPLICE> 4)"), "(0 <+ 1 2> 4)");
        assert_eq!(eval("(0 %<CHTYPE '(<+ 1 2>) SPLICE> 4)"), "(0 3 4)");
    }

    #[test]
    fn a_read_macro_splice_at_top_level_is_evaluated_piece_by_piece() {
        assert_eq!(
            eval("%<CHTYPE '(<SETG A 1> <SETG B 2>) SPLICE> <+ ,A ,B>"),
            "3"
        );
    }

    #[test]
    fn a_read_macro_splice_has_nowhere_to_go_behind_a_prefix() {
        // ZILF quotes the first element and lets the rest spill into
        // whatever is around the quote, which looks like an accident. Here
        // it's an error.
        assert_eq!(fail("'%<CHTYPE (1 2) SPLICE>"), ErrorKind::StraySplice);
        assert_eq!(eval("'%<CHTYPE (1) SPLICE>"), "1");
    }
}
