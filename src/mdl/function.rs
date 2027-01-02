//! Functions written in MDL: making them, and applying them to arguments.
//!
//! A function is a list. Its first element is the parameter list and the
//! rest is the body. Applying one binds the parameters as local values,
//! evaluates the body, and takes the bindings away again. Scoping is dynamic:
//! while a function is running, whatever it calls can see its locals.

use std::collections::VecDeque;

use super::atom::{AtomId, known};
use super::error::{Cause, Control, ErrorKind, MdlError, Unwind};
use super::value::{Data, FrameId, List, Value};
use super::{Binding, EvalResult, Interp};
use crate::source::Span;

/// The arguments something is being applied to.
pub(super) enum Args {
    /// Arguments as they were written in a form, not evaluated yet.
    Written {
        rest: List,
        /// Values from a segment that has been evaluated but not used up.
        spliced: VecDeque<Value>,
    },
    /// Arguments that are already values, as `APPLY` and `MAPF` have them.
    Evaluated(VecDeque<Value>),
}

impl Args {
    pub(super) fn unevaluated(list: List) -> Self {
        Args::Written {
            rest: list,
            spliced: VecDeque::new(),
        }
    }

    pub(super) fn evaluated(values: Vec<Value>) -> Self {
        Args::Evaluated(values.into())
    }

    /// The next argument, evaluated if it hasn't been.
    fn next_value(&mut self, interp: &mut Interp) -> Result<Option<Value>, Unwind> {
        match self {
            Args::Evaluated(values) => Ok(values.pop_front()),
            Args::Written { rest, spliced } => loop {
                if let Some(value) = spliced.pop_front() {
                    return Ok(Some(value));
                }
                let Some((item, span)) = rest.cells().next() else {
                    return Ok(None);
                };
                *rest = rest.rest();
                if let Some(values) = interp.eval_segment(&item, span)? {
                    spliced.extend(values);
                    continue;
                }
                let value = interp.eval_at(&item, span)?;
                match value.as_splicing() {
                    Some(values) => spliced.extend(values.iter()),
                    None => return Ok(Some(value)),
                }
            },
        }
    }

    /// The next argument just as it stands, without evaluating it.
    fn next_written(&mut self) -> Option<Value> {
        match self {
            Args::Evaluated(values) => values.pop_front(),
            Args::Written { rest, spliced } => spliced.pop_front().or_else(|| {
                let item = rest.first()?;
                *rest = rest.rest();
                Some(item)
            }),
        }
    }

    /// All the arguments that are left, evaluated.
    pub(super) fn into_values(self, interp: &mut Interp) -> Result<Vec<Value>, Unwind> {
        match self {
            Args::Evaluated(values) => Ok(values.into()),
            Args::Written { rest, spliced } => {
                let mut values: Vec<Value> = spliced.into();
                values.extend(interp.eval_items(rest.cells())?);
                Ok(values)
            }
        }
    }

    /// All the arguments that are left, just as they stand.
    pub(super) fn into_written(self) -> List {
        match self {
            Args::Evaluated(values) => List::from_values(values),
            Args::Written { rest, spliced } if spliced.is_empty() => rest,
            Args::Written { rest, spliced } => {
                let mut cells: Vec<_> = spliced.into_iter().map(|value| (value, None)).collect();
                cells.extend(rest.cells());
                List::from_cells(cells)
            }
        }
    }
}

/// One parameter, or one local of a `PROG`.
pub(super) struct Param {
    atom: AtomId,
    /// Whether the argument is taken as written instead of evaluated.
    quoted: bool,
    /// What to evaluate for a value when no argument supplies one.
    default: Option<(Value, Option<Span>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rest {
    /// `"ARGS"`: the leftover arguments as written.
    Args,
    /// `"TUPLE"`: the leftover arguments, evaluated.
    Tuple,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Required,
    Optional,
    AfterRest,
    Aux,
}

/// A parameter list, taken apart.
#[derive(Default)]
pub(super) struct Params {
    required: Vec<Param>,
    optional: Vec<Param>,
    rest: Option<(Rest, AtomId)>,
    pub(super) aux: Vec<Param>,
    /// The atom that gets the activation of each call.
    activation: Option<AtomId>,
}

impl Params {
    /// Takes a parameter list apart. With `bindings_only` it's the binding
    /// list of a `PROG` instead, where only locals are allowed.
    pub(super) fn parse(
        interp: &Interp,
        list: &List,
        bindings_only: bool,
    ) -> Result<Params, MdlError> {
        let mut params = Params::default();
        let mut section = if bindings_only {
            Section::Aux
        } else {
            Section::Required
        };
        let mut seen_optional = false;
        let mut seen_aux = false;

        let mut cells = list.cells();
        while let Some((item, span)) = cells.next() {
            let bad = |reason| interp.error_at(ErrorKind::BadParameters { reason }, span);

            if let Some(clause) = item.as_string() {
                if bindings_only {
                    return Err(bad("only atoms and (atom value) pairs can go here"));
                }
                match clause.text().as_str() {
                    "OPTIONAL" | "OPT" => {
                        if seen_optional {
                            return Err(bad("there's more than one \"OPTIONAL\""));
                        }
                        if section != Section::Required {
                            return Err(bad(
                                "\"OPTIONAL\" has to come before \"ARGS\", \"TUPLE\", and \"AUX\"",
                            ));
                        }
                        seen_optional = true;
                        section = Section::Optional;
                    }
                    "AUX" | "EXTRA" => {
                        if seen_aux {
                            return Err(bad("there's more than one \"AUX\""));
                        }
                        seen_aux = true;
                        section = Section::Aux;
                    }
                    name @ ("ARGS" | "TUPLE") => {
                        if params.rest.is_some() || section == Section::Aux {
                            return Err(bad(
                                "\"ARGS\" or \"TUPLE\" can only appear once, before \"AUX\"",
                            ));
                        }
                        let Some(atom) = cells.next().and_then(|(next, _)| next.as_atom()) else {
                            return Err(bad("\"ARGS\" or \"TUPLE\" has to be followed by an atom"));
                        };
                        let kind = if name == "ARGS" {
                            Rest::Args
                        } else {
                            Rest::Tuple
                        };
                        params.rest = Some((kind, atom));
                        section = Section::AfterRest;
                    }
                    "NAME" | "ACT" => {
                        if params.activation.is_some() {
                            return Err(bad("there's more than one \"NAME\""));
                        }
                        let Some(atom) = cells.next().and_then(|(next, _)| next.as_atom()) else {
                            return Err(bad("\"NAME\" has to be followed by an atom"));
                        };
                        params.activation = Some(atom);
                    }
                    _ => return Err(bad("there's a clause here that isn't recognized")),
                }
                continue;
            }

            let Some(param) = Param::parse(&item) else {
                return Err(bad(
                    "each parameter has to be an atom, a quoted atom, or an (atom value) pair",
                ));
            };
            match section {
                Section::Required if param.default.is_some() => {
                    return Err(bad(
                        "a required parameter can't have a default (is an \"OPTIONAL\" or \"AUX\" missing?)",
                    ));
                }
                Section::Required => params.required.push(param),
                Section::Optional => params.optional.push(param),
                Section::Aux => params.aux.push(param),
                Section::AfterRest => {
                    return Err(bad(
                        "only \"AUX\" or \"NAME\" can follow \"ARGS\" or \"TUPLE\"",
                    ));
                }
            }
        }

        Ok(params)
    }
}

impl Param {
    fn parse(item: &Value) -> Option<Param> {
        if let Some((atom, quoted)) = parameter_atom(item) {
            return Some(Param {
                atom,
                quoted,
                default: None,
            });
        }

        // Otherwise it has to be a pair: the parameter and its default.
        let mut cells = item.as_list()?.cells();
        let (target, _) = cells.next()?;
        let default = cells.next()?;
        if cells.next().is_some() {
            return None;
        }
        let (atom, quoted) = parameter_atom(&target)?;
        Some(Param {
            atom,
            quoted,
            default: Some(default),
        })
    }
}

/// Reads `X` or `'X`, and says which it was.
fn parameter_atom(item: &Value) -> Option<(AtomId, bool)> {
    if let Some(atom) = item.as_atom() {
        return Some((atom, false));
    }
    let Data::List(form) = item.data() else {
        return None;
    };
    if item.ty() != known::FORM {
        return None;
    }
    let mut items = form.iter();
    match (items.next(), items.next(), items.next()) {
        (Some(head), Some(operand), None) if head.as_atom() == Some(known::QUOTE) => {
            operand.as_atom().map(|atom| (atom, true))
        }
        _ => None,
    }
}

/// What a running body is, which decides what it catches.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Body {
    /// Catches only what names its activation. A `RETURN` that names nothing
    /// doesn't get out of a function: it's an error, as it is in ZILF.
    Function,
    /// Catches a `RETURN` or `AGAIN` that names nothing, too.
    Prog,
    /// Like `Prog`, and starts over whenever it reaches the end.
    Repeat,
    /// Catches only what names its activation, and lets the rest through.
    Bind,
}

impl Interp {
    /// Applies a function to arguments.
    pub(super) fn apply_function(
        &mut self,
        function: &List,
        mut args: Args,
        name: Option<AtomId>,
    ) -> EvalResult {
        let params = match function.first().as_ref().and_then(Value::as_list) {
            Some(list) => Params::parse(self, list, false)?,
            None => return Err(self.error(ErrorKind::BadFunction).into()),
        };
        let body = function.rest();
        if body.is_empty() {
            return Err(self.error(ErrorKind::BadFunction).into());
        }

        // Arguments are evaluated before any parameter is bound, so they
        // can't see the bindings they're about to become.
        let (supplied, given) = self.take_arguments(&params, &mut args, name)?;

        let base = self.locals.len();
        self.locals.extend(supplied);
        let frame = self.new_frame();
        let result = self
            .bind_defaults(&params, given, frame)
            .and_then(|()| self.run_body(&body, frame, Body::Function));
        self.locals.truncate(base);
        result
    }

    /// Matches arguments to parameters. Returns the bindings to make, and
    /// how many of the optional parameters got an argument.
    fn take_arguments(
        &mut self,
        params: &Params,
        args: &mut Args,
        name: Option<AtomId>,
    ) -> Result<(Vec<Binding>, usize), Unwind> {
        let mut supplied = Vec::new();

        for param in &params.required {
            let Some(value) = self.take_argument(param, args)? else {
                let function = self.function_name(name);
                return Err(self.error(ErrorKind::TooFewArguments { function }).into());
            };
            supplied.push((param.atom, Some(value)));
        }

        let mut given = 0;
        for param in &params.optional {
            let Some(value) = self.take_argument(param, args)? else {
                break;
            };
            supplied.push((param.atom, Some(value)));
            given += 1;
        }

        match params.rest {
            Some((Rest::Args, atom)) => {
                let mut written = Vec::new();
                while let Some(value) = args.next_written() {
                    written.push(value);
                }
                supplied.push((atom, Some(Value::list(List::from_values(written)))));
            }
            Some((Rest::Tuple, atom)) => {
                let mut values = Vec::new();
                while let Some(value) = args.next_value(self)? {
                    values.push(value);
                }
                supplied.push((atom, Some(Value::list(List::from_values(values)))));
            }
            None => {
                if args.next_value(self)?.is_some() {
                    let function = self.function_name(name);
                    return Err(self.error(ErrorKind::TooManyArguments { function }).into());
                }
            }
        }

        Ok((supplied, given))
    }

    fn take_argument(&mut self, param: &Param, args: &mut Args) -> Result<Option<Value>, Unwind> {
        if param.quoted {
            Ok(args.next_written())
        } else {
            args.next_value(self)
        }
    }

    /// Binds the parameters that no argument reached: optional ones that
    /// were left off, the `"AUX"` locals, and the activation. Defaults are
    /// evaluated in order, so each can use the parameters before it.
    fn bind_defaults(
        &mut self,
        params: &Params,
        given: usize,
        frame: FrameId,
    ) -> Result<(), Unwind> {
        self.bind_locals(params.optional.get(given..).unwrap_or(&[]))?;
        self.bind_locals(&params.aux)?;
        if let Some(atom) = params.activation {
            self.bind(atom, Some(Value::activation(frame)));
        }
        Ok(())
    }

    /// Binds each of these to its default, or to nothing if it has none.
    pub(super) fn bind_locals(&mut self, params: &[Param]) -> Result<(), Unwind> {
        for param in params {
            let value = match &param.default {
                Some((default, _)) if param.quoted => Some(default.clone()),
                Some((default, span)) => Some(self.eval_at(default, *span)?),
                None => None,
            };
            self.bind(param.atom, value);
        }
        Ok(())
    }

    /// Evaluates a body, catching whatever `RETURN` or `AGAIN` is meant for
    /// it.
    pub(super) fn run_body(&mut self, body: &List, frame: FrameId, kind: Body) -> EvalResult {
        let catches_unnamed = matches!(kind, Body::Prog | Body::Repeat);

        loop {
            let (control, span) = match self.eval_sequence(body) {
                Ok(_) if kind == Body::Repeat => continue,
                Ok(value) => return Ok(value),
                Err(unwind) => match unwind.into_cause() {
                    Cause::Control { kind, span } => (kind, span),
                    Cause::Error(error) => return Err(error.into()),
                },
            };

            let mine = |target: Option<FrameId>| match target {
                Some(target) => target == frame,
                None => catches_unnamed,
            };
            match control {
                Control::Return { value, target } if mine(target) => return Ok(value),
                Control::Again { target } if mine(target) => {}
                Control::Return { target: None, .. } | Control::Again { target: None }
                    if kind == Body::Function =>
                {
                    return Err(Unwind::control(control, span).into_error().into());
                }
                _ => return Err(Unwind::control(control, span)),
            }
        }
    }

    /// Evaluates expressions in order and returns the value of the last.
    fn eval_sequence(&mut self, body: &List) -> EvalResult {
        let mut result = Value::falsy();
        for (expr, span) in body.cells() {
            result = self.eval_at(&expr, span)?;
        }
        Ok(result)
    }

    fn function_name(&self, name: Option<AtomId>) -> String {
        match name {
            Some(atom) => self.atoms.name(atom).to_owned(),
            None => "an unnamed function".to_owned(),
        }
    }

    /// Builds a function from what `FUNCTION` or `DEFINE` was given: an
    /// optional atom to name the activation, the parameter list, and the
    /// body.
    fn make_function(&mut self, args: &List) -> Result<List, MdlError> {
        let mut rest = args.clone();
        let activation = rest.first().as_ref().and_then(Value::as_atom);
        if activation.is_some() {
            rest = rest.rest();
        }

        let expected = "a parameter list and at least 1 expression";
        let Some((params, span)) = rest.cells().next() else {
            return Err(self.wrong_count(expected, args.len()));
        };
        let Some(list) = params.as_list() else {
            let reason = "the parameters have to be in a list";
            return Err(self.error_at(ErrorKind::BadParameters { reason }, span));
        };
        let body = rest.rest();
        if body.is_empty() {
            return Err(self.wrong_count(expected, args.len()));
        }

        // Complain about a bad parameter list now, not at the first call.
        Params::parse(self, list, false)?;

        let Some(activation) = activation else {
            return Ok(rest);
        };
        let mut named: Vec<_> = list.cells().collect();
        named.push((Value::string("NAME"), None));
        named.push((Value::atom(activation), None));
        let mut cells = vec![(Value::list(List::from_cells(named)), span)];
        cells.extend(body.cells());
        Ok(List::from_cells(cells))
    }
}

/// `<FUNCTION (params) body...>` makes a function.
pub(super) fn function(interp: &mut Interp, args: &List) -> EvalResult {
    Ok(Value::function(interp.make_function(args)?))
}

/// `<DEFINE name (params) body...>` makes a function and gives it to an
/// atom as its global value.
pub(super) fn define(interp: &mut Interp, args: &List) -> EvalResult {
    define_as(interp, args, Value::function)
}

/// Does the work of `DEFINE` and `DEFMAC`, which differ only in what they
/// make of the function once it's built.
pub(super) fn define_as(
    interp: &mut Interp,
    args: &List,
    finish: impl FnOnce(List) -> Value,
) -> EvalResult {
    let Some((first, span)) = args.cells().next() else {
        let expected = "a name, a parameter list, and at least 1 expression";
        return Err(interp.wrong_count(expected, 0).into());
    };
    let Some(atom) = first.as_atom() else {
        let kind = ErrorKind::WrongType {
            builtin: interp.calling,
            index: 1,
            expected: "an ATOM",
            found: interp.type_name(&first),
        };
        return Err(interp.error_at(kind, span).into());
    };
    if interp.global(atom).is_some() && !interp.redefining() {
        let name = interp.atoms().name(atom).to_owned();
        return Err(interp.error(ErrorKind::AlreadyDefined { name }).into());
    }

    let function = interp.make_function(&args.rest())?;
    interp.set_global(atom, finish(function));
    Ok(first)
}

/// `<APPLY f args...>` applies `f` to arguments that are already evaluated.
pub(super) fn apply(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let Some((applicable, rest)) = args.split_first() else {
        return Err(interp
            .wrong_count("something to apply and its arguments", 0)
            .into());
    };
    interp.apply(applicable, Args::evaluated(rest.to_vec()), None)
}

#[cfg(test)]
mod tests {
    use super::super::ErrorKind;
    use super::super::testing::{eval, fail, fail_span};

    #[test]
    fn define_gives_an_atom_a_function() {
        assert_eq!(eval("<DEFINE INC (X) <+ .X 1>>"), "INC");
        assert_eq!(eval("<DEFINE INC (X) <+ .X 1>> <INC 2>"), "3");
        assert_eq!(eval("<DEFINE INC (X) <+ .X 1>> <TYPE ,INC>"), "FUNCTION");
    }

    #[test]
    fn a_function_prints_as_its_parameters_and_body() {
        assert_eq!(
            eval("<DEFINE INC (X) <+ .X 1>> ,INC"),
            "#FUNCTION ((X) <+ .X 1>)"
        );
        assert_eq!(eval("<FUNCTION (X) .X>"), "#FUNCTION ((X) .X)");
    }

    #[test]
    fn a_function_can_be_called_without_ever_having_a_name() {
        assert_eq!(eval("<<FUNCTION (X) <* .X 2>> 4>"), "8");
        assert_eq!(eval("<#FUNCTION ((X) .X) 9>"), "9");
    }

    #[test]
    fn the_value_of_a_function_is_its_last_expression() {
        assert_eq!(eval("<DEFINE F () 1 2 3> <F>"), "3");
    }

    #[test]
    fn the_number_of_arguments_has_to_match() {
        assert_eq!(
            fail("<DEFINE F (X) .X> <F>"),
            ErrorKind::TooFewArguments {
                function: "F".into()
            }
        );
        assert_eq!(
            fail("<DEFINE F (X) .X> <F 1 2>"),
            ErrorKind::TooManyArguments {
                function: "F".into()
            }
        );
        assert_eq!(
            fail("<<FUNCTION (X) .X>>"),
            ErrorKind::TooFewArguments {
                function: "an unnamed function".into()
            }
        );
    }

    #[test]
    fn parameters_go_away_when_the_function_returns() {
        assert_eq!(eval("<DEFINE F (X) .X> <F 1> <ASSIGNED? X>"), "#FALSE ()");
    }

    #[test]
    fn a_parameter_hides_an_outer_value_of_the_same_atom() {
        assert_eq!(
            eval("<DEFINE F (X) <SET X 9> .X> <SET X 1> (<F 2> .X)"),
            "(9 1)"
        );
    }

    /// Scoping is dynamic: a function sees the locals of whoever called it.
    #[test]
    fn a_function_sees_its_callers_locals() {
        assert_eq!(
            eval("<DEFINE INNER () .X> <DEFINE OUTER (X) <INNER>> <OUTER 42>"),
            "42"
        );
    }

    #[test]
    fn arguments_are_evaluated_before_any_parameter_is_bound() {
        assert_eq!(
            eval("<DEFINE F (X Y) (.X .Y)> <SET X 1> <PROG ((Y 2)) <F .Y .X>>"),
            "(2 1)"
        );
    }

    /// ZILF keeps a new local made inside a function from outliving the
    /// call.
    #[test]
    fn a_local_first_set_inside_a_function_goes_away_with_it() {
        assert_eq!(
            eval("<DEFINE F () <SET Q 5>> <F> <ASSIGNED? Q>"),
            "#FALSE ()"
        );
    }

    #[test]
    fn a_local_set_while_evaluating_an_argument_belongs_to_the_caller() {
        assert_eq!(eval("<DEFINE F (X) .X> <F <SET Q 5>> .Q"), "5");
    }

    #[test]
    fn optional_parameters_can_be_left_off() {
        let define = "<DEFINE F (A \"OPTIONAL\" (B 10) C) \
                      <COND (<ASSIGNED? C> (.A .B .C)) (T (.A .B))>>";

        assert_eq!(eval(&format!("{define} <F 1>")), "(1 10)");
        assert_eq!(eval(&format!("{define} <F 1 2>")), "(1 2)");
        assert_eq!(eval(&format!("{define} <F 1 2 3>")), "(1 2 3)");
        assert_eq!(
            fail(&format!("{define} <F 1 2 3 4>")),
            ErrorKind::TooManyArguments {
                function: "F".into()
            }
        );
    }

    #[test]
    fn optional_can_be_spelled_opt() {
        assert_eq!(
            eval("<DEFINE F (A \"OPT\" B) <ASSIGNED? B>> (<F 1> <F 1 2>)"),
            "(#FALSE () T)"
        );
    }

    #[test]
    fn a_default_can_use_the_parameters_before_it() {
        assert_eq!(eval("<DEFINE F (A \"OPTIONAL\" (B .A)) .B> <F 3>"), "3");
    }

    #[test]
    fn aux_parameters_are_locals_that_take_no_argument() {
        assert_eq!(
            eval("<DEFINE F (A \"AUX\" (B <+ .A 1>) C) (.A .B <ASSIGNED? C>)> <F 1>"),
            "(1 2 #FALSE ())"
        );
        assert_eq!(
            eval("<DEFINE F (A \"EXTRA\" (B 2)) (.A .B)> <F 1>"),
            "(1 2)"
        );
        assert_eq!(
            fail("<DEFINE F (\"AUX\" B) 1> <F 1>"),
            ErrorKind::TooManyArguments {
                function: "F".into()
            }
        );
    }

    #[test]
    fn reading_a_local_that_is_bound_but_has_no_value_is_an_error() {
        assert_eq!(
            fail("<DEFINE F (\"AUX\" X) .X> <SET X 1> <F>"),
            ErrorKind::UnassignedLocal { name: "X".into() }
        );
    }

    /// In MDL a `"TUPLE"` parameter gets a `TUPLE`. ZILF hands over a list.
    #[test]
    fn tuple_collects_the_leftover_arguments_evaluated() {
        assert_eq!(
            eval("<DEFINE F (A \"TUPLE\" R) (.A <TYPE .R> .R)> <F 1 <+ 1 1> 3>"),
            "(1 LIST (2 3))"
        );
        assert_eq!(eval("<DEFINE F (A \"TUPLE\" R) .R> <F 1>"), "()");
        assert_eq!(
            eval("<DEFINE F (\"TUPLE\" R \"AUX\" (Z 1)) (.R .Z)> <F 1 2>"),
            "((1 2) 1)"
        );
    }

    #[test]
    fn args_collects_the_leftover_arguments_as_written() {
        assert_eq!(
            eval("<DEFINE F (A \"ARGS\" R) (.A .R)> <F 1 <+ 1 1> 3>"),
            "(1 (<+ 1 1> 3))"
        );
    }

    #[test]
    fn a_quoted_parameter_takes_its_argument_as_written() {
        assert_eq!(
            eval("<DEFINE F ('A B) (.A .B)> <F <+ 1 1> <+ 1 1>>"),
            "(<+ 1 1> 2)"
        );
        assert_eq!(
            eval("<DEFINE F (\"OPTIONAL\" 'A) .A> <F <+ 1 2>>"),
            "<+ 1 2>"
        );
        assert_eq!(
            eval("<DEFINE F (\"OPT\" ('A 1)) .A> (<F> <F <+ 1 1>>)"),
            "(1 <+ 1 1>)"
        );
    }

    #[test]
    fn a_segment_can_supply_several_arguments() {
        assert_eq!(eval("<DEFINE F (A B) (.A .B)> <F !'(1 2)>"), "(1 2)");
        assert_eq!(
            eval("<DEFINE F (A \"OPT\" B \"TUPLE\" C) (.A .B .C)> <F 0 !'(1 2 3)>"),
            "(0 1 (2 3))"
        );
        assert_eq!(
            fail("<DEFINE F (X) .X> <F !'()>"),
            ErrorKind::TooFewArguments {
                function: "F".into()
            }
        );
    }

    #[test]
    fn a_declaration_in_a_function_body_is_harmless() {
        assert_eq!(eval("<DEFINE F (X) #DECL ((X) FIX) .X> <F 1>"), "1");
    }

    #[test]
    fn a_function_can_call_itself() {
        assert_eq!(
            eval("<DEFINE FACT (N) <COND (<0? .N> 1) (T <* .N <FACT <- .N 1>>>)>> <FACT 10>"),
            "3628800"
        );
    }

    #[test]
    fn a_bad_parameter_list_is_caught_when_the_function_is_made() {
        assert!(matches!(
            fail("<DEFINE F (5) 1>"),
            ErrorKind::BadParameters { .. }
        ));
        assert!(matches!(
            fail("<DEFINE F (A \"FROB\" B) 1>"),
            ErrorKind::BadParameters { .. }
        ));
        assert!(matches!(
            fail("<DEFINE F ((A 1)) 1>"),
            ErrorKind::BadParameters { .. }
        ));
        assert!(matches!(
            fail("<DEFINE F (\"OPT\" A \"OPT\" B) 1>"),
            ErrorKind::BadParameters { .. }
        ));
        assert!(matches!(
            fail("<DEFINE F (\"AUX\" A \"OPT\" B) 1>"),
            ErrorKind::BadParameters { .. }
        ));
        assert!(matches!(
            fail("<DEFINE F (\"TUPLE\" 'A) 1>"),
            ErrorKind::BadParameters { .. }
        ));
        assert!(matches!(
            fail("<DEFINE F (\"OPT\" (A 1 2)) 1>"),
            ErrorKind::BadParameters { .. }
        ));
        assert!(matches!(
            fail("<FUNCTION 5 1>"),
            ErrorKind::BadParameters { .. }
        ));
    }

    #[test]
    fn a_bad_parameter_is_where_the_error_points() {
        assert_eq!(fail_span("<DEFINE F (A 5) 1>"), (13, 14));
    }

    #[test]
    fn a_function_needs_a_body() {
        assert!(matches!(
            fail("<DEFINE F ()>"),
            ErrorKind::WrongArgCount {
                builtin: "DEFINE",
                ..
            }
        ));
        assert!(matches!(
            fail("<FUNCTION ()>"),
            ErrorKind::WrongArgCount {
                builtin: "FUNCTION",
                ..
            }
        ));
        assert_eq!(fail("<#FUNCTION (()) 1>"), ErrorKind::BadFunction);
        assert_eq!(fail("<#FUNCTION (5 6)>"), ErrorKind::BadFunction);
    }

    /// ZILF won't let `DEFINE` replace a global value, whatever it is.
    #[test]
    fn define_refuses_an_atom_that_already_has_a_global_value() {
        assert_eq!(
            fail("<DEFINE F () 1> <DEFINE F () 2>"),
            ErrorKind::AlreadyDefined { name: "F".into() }
        );
        assert_eq!(
            fail("<SETG F 1> <DEFINE F () 2>"),
            ErrorKind::AlreadyDefined { name: "F".into() }
        );
        assert_eq!(eval("<DEFINE F () 1> <SETG F 5> ,F"), "5");
    }

    #[test]
    fn define_takes_its_name_as_written() {
        assert!(matches!(
            fail("<SET NAME F> <DEFINE .NAME () 1>"),
            ErrorKind::WrongType {
                builtin: "DEFINE",
                index: 1,
                ..
            }
        ));
    }

    #[test]
    fn an_activation_can_be_named_ahead_of_the_parameters() {
        assert_eq!(
            eval("<FUNCTION ACT (X) 1>"),
            "#FUNCTION ((X \"NAME\" ACT) 1)"
        );
        assert_eq!(eval("<DEFINE F ACT (X) <RETURN 7 .ACT> 8> <F 1>"), "7");
    }

    #[test]
    fn apply_calls_something_with_arguments_already_evaluated() {
        assert_eq!(eval("<APPLY ,+ 1 2>"), "3");
        assert_eq!(eval("<DEFINE F (X) <+ .X 1>> <APPLY ,F 5>"), "6");
        assert_eq!(eval("<APPLY <FUNCTION ('X) .X> '<+ 1 2>>"), "<+ 1 2>");
        assert_eq!(eval("<APPLY ,QUOTE 5>"), "5");
        assert_eq!(
            fail("<APPLY \"lamp\" 1>"),
            ErrorKind::NotApplicable {
                ty: "STRING".into()
            }
        );
    }

    #[test]
    fn eval_evaluates_a_second_time() {
        assert_eq!(eval("<EVAL '<+ 1 2>>"), "3");
        assert_eq!(eval("<SET X '<+ 1 2>> <EVAL .X>"), "3");
        assert_eq!(eval("<EVAL 5>"), "5");
    }

    #[test]
    fn list_and_vector_build_structures_from_their_arguments() {
        assert_eq!(eval("<LIST 1 <+ 1 1>>"), "(1 2)");
        assert_eq!(eval("<LIST>"), "()");
        assert_eq!(eval("<VECTOR 1 2>"), "[1 2]");
        assert_eq!(eval("<LIST 0 !'(1 2)>"), "(0 1 2)");
    }
}
