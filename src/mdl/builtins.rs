//! The built-in subroutines.
//!
//! A `SUBR` gets its arguments already evaluated. An `FSUBR` gets them as
//! written and decides for itself what to evaluate.

use super::atom::known;
use super::error::ErrorKind;
use super::value::{Data, List, Value};
use super::{
    BuiltinFn, EvalResult, Interp, control, define, function, load, macros, print, structure, types,
};

pub(super) const BUILTINS: &[(&str, BuiltinFn)] = &[
    ("+", BuiltinFn::Subr(add)),
    ("-", BuiltinFn::Subr(subtract)),
    ("*", BuiltinFn::Subr(multiply)),
    ("/", BuiltinFn::Subr(divide)),
    ("MOD", BuiltinFn::Subr(modulo)),
    ("MIN", BuiltinFn::Subr(min)),
    ("MAX", BuiltinFn::Subr(max)),
    ("ABS", BuiltinFn::Subr(abs)),
    ("==?", BuiltinFn::Subr(identical)),
    ("N==?", BuiltinFn::Subr(not_identical)),
    ("=?", BuiltinFn::Subr(equal)),
    ("N=?", BuiltinFn::Subr(not_equal)),
    ("L?", BuiltinFn::Subr(less)),
    ("L=?", BuiltinFn::Subr(less_or_equal)),
    ("G?", BuiltinFn::Subr(greater)),
    ("G=?", BuiltinFn::Subr(greater_or_equal)),
    ("0?", BuiltinFn::Subr(is_zero)),
    ("1?", BuiltinFn::Subr(is_one)),
    ("NOT", BuiltinFn::Subr(not)),
    ("TYPE", BuiltinFn::Subr(type_of)),
    ("SETG", BuiltinFn::Subr(setg)),
    ("SET", BuiltinFn::Subr(set)),
    ("GVAL", BuiltinFn::Subr(gval)),
    ("LVAL", BuiltinFn::Subr(lval)),
    ("GASSIGNED?", BuiltinFn::Subr(is_gassigned)),
    ("ASSIGNED?", BuiltinFn::Subr(is_assigned)),
    ("QUOTE", BuiltinFn::Fsubr(quote)),
    ("COND", BuiltinFn::Fsubr(cond)),
    ("AND", BuiltinFn::Fsubr(and)),
    ("OR", BuiltinFn::Fsubr(or)),
    ("LIST", BuiltinFn::Subr(list)),
    ("VECTOR", BuiltinFn::Subr(vector)),
    ("EVAL", BuiltinFn::Subr(eval)),
    ("APPLY", BuiltinFn::Subr(function::apply)),
    ("FUNCTION", BuiltinFn::Fsubr(function::function)),
    ("DEFINE", BuiltinFn::Fsubr(function::define)),
    ("VERSION", BuiltinFn::Subr(define::version)),
    ("CONSTANT", BuiltinFn::Subr(define::constant)),
    ("GLOBAL", BuiltinFn::Subr(define::global)),
    ("ROUTINE", BuiltinFn::Fsubr(define::routine)),
    ("TABLE", BuiltinFn::Subr(define::table)),
    ("LTABLE", BuiltinFn::Subr(define::ltable)),
    ("PTABLE", BuiltinFn::Subr(define::ptable)),
    ("PLTABLE", BuiltinFn::Subr(define::pltable)),
    ("ITABLE", BuiltinFn::Subr(define::itable)),
    ("INSERT-FILE", BuiltinFn::Subr(load::insert_file)),
    ("FLOAD", BuiltinFn::Subr(load::insert_file)),
    ("PRINC", BuiltinFn::Subr(print::princ)),
    ("PRIN1", BuiltinFn::Subr(print::prin1)),
    ("PRINT", BuiltinFn::Subr(print::print)),
    ("CRLF", BuiltinFn::Subr(print::crlf)),
    ("DEFMAC", BuiltinFn::Fsubr(macros::defmac)),
    ("EXPAND", BuiltinFn::Subr(macros::expand)),
    ("PROG", BuiltinFn::Fsubr(control::prog)),
    ("REPEAT", BuiltinFn::Fsubr(control::repeat)),
    ("BIND", BuiltinFn::Fsubr(control::bind)),
    ("RETURN", BuiltinFn::Subr(control::ret)),
    ("AGAIN", BuiltinFn::Subr(control::again)),
    ("MAPF", BuiltinFn::Subr(control::mapf)),
    ("MAPR", BuiltinFn::Subr(control::mapr)),
    ("MAPRET", BuiltinFn::Subr(control::mapret)),
    ("MAPSTOP", BuiltinFn::Subr(control::mapstop)),
    ("MAPLEAVE", BuiltinFn::Subr(control::mapleave)),
    ("NTH", BuiltinFn::Subr(structure::nth)),
    ("REST", BuiltinFn::Subr(structure::rest)),
    ("PUT", BuiltinFn::Subr(structure::put)),
    ("PUTREST", BuiltinFn::Subr(structure::putrest)),
    ("BACK", BuiltinFn::Subr(structure::back)),
    ("TOP", BuiltinFn::Subr(structure::top)),
    ("LENGTH", BuiltinFn::Subr(structure::length)),
    ("LENGTH?", BuiltinFn::Subr(structure::length_at_most)),
    ("EMPTY?", BuiltinFn::Subr(structure::is_empty)),
    ("CONS", BuiltinFn::Subr(structure::cons)),
    ("FORM", BuiltinFn::Subr(structure::form)),
    ("TUPLE", BuiltinFn::Subr(vector)),
    ("STRING", BuiltinFn::Subr(structure::string)),
    ("ILIST", BuiltinFn::Subr(structure::ilist)),
    ("IVECTOR", BuiltinFn::Subr(structure::ivector)),
    ("ISTRING", BuiltinFn::Subr(structure::istring)),
    ("MEMQ", BuiltinFn::Subr(structure::memq)),
    ("MEMBER", BuiltinFn::Subr(structure::member)),
    ("SUBSTRUC", BuiltinFn::Subr(structure::substruc)),
    ("CHTYPE", BuiltinFn::Subr(types::chtype)),
    ("NEWTYPE", BuiltinFn::Subr(types::newtype)),
    ("PRIMTYPE", BuiltinFn::Subr(types::primtype)),
    ("TYPEPRIM", BuiltinFn::Subr(types::typeprim)),
    ("TYPE?", BuiltinFn::Subr(types::is_type)),
    ("VALID-TYPE?", BuiltinFn::Subr(types::is_valid_type)),
    ("STRUCTURED?", BuiltinFn::Subr(types::is_structured)),
    ("APPLICABLE?", BuiltinFn::Subr(types::is_applicable)),
    ("SPNAME", BuiltinFn::Subr(types::spname)),
    ("PNAME", BuiltinFn::Subr(types::spname)),
    ("PARSE", BuiltinFn::Subr(types::parse)),
    ("LPARSE", BuiltinFn::Subr(types::lparse)),
    ("UNPARSE", BuiltinFn::Subr(types::unparse)),
    ("ASCII", BuiltinFn::Subr(types::ascii)),
    ("GETPROP", BuiltinFn::Subr(types::getprop)),
    ("PUTPROP", BuiltinFn::Subr(types::putprop)),
];

// Arithmetic. Numbers are 32 bits and wrap around on overflow.

fn add(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let numbers = interp.fix_args(args)?;
    Ok(Value::fix(
        numbers.iter().fold(0, |sum, &n| sum.wrapping_add(n)),
    ))
}

fn multiply(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let numbers = interp.fix_args(args)?;
    Ok(Value::fix(
        numbers
            .iter()
            .fold(1, |product, &n| product.wrapping_mul(n)),
    ))
}

/// With one argument, subtracts it from zero. With more, subtracts the rest
/// from the first.
fn subtract(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let numbers = interp.fix_args(args)?;
    let result = match numbers.as_slice() {
        [] => 0,
        [only] => 0i32.wrapping_sub(*only),
        [first, rest @ ..] => rest.iter().fold(*first, |left, &n| left.wrapping_sub(n)),
    };
    Ok(Value::fix(result))
}

/// With one argument, divides one by it. With more, divides the first by
/// each of the rest in turn. Division truncates toward zero.
fn divide(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let numbers = interp.fix_args(args)?;
    let (mut result, divisors) = match numbers.as_slice() {
        [] => (1, &[][..]),
        [only] => (1, std::slice::from_ref(only)),
        [first, rest @ ..] => (*first, rest),
    };
    for &divisor in divisors {
        if divisor == 0 {
            return Err(interp.error(ErrorKind::DivisionByZero).into());
        }
        result = result.wrapping_div(divisor);
    }
    Ok(Value::fix(result))
}

/// The remainder of a division, taking the sign of the number divided.
fn modulo(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    let numbers = interp.fix_args(args)?;
    let (left, right) = (numbers[0], numbers[1]);
    if right == 0 {
        return Err(interp.error(ErrorKind::DivisionByZero).into());
    }
    Ok(Value::fix(left.wrapping_rem(right)))
}

fn min(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let numbers = interp.fix_args(args)?;
    Ok(Value::fix(numbers.into_iter().fold(i32::MAX, i32::min)))
}

fn max(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let numbers = interp.fix_args(args)?;
    Ok(Value::fix(numbers.into_iter().fold(i32::MIN, i32::max)))
}

fn abs(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    Ok(Value::fix(interp.fix_arg(args, 0)?.wrapping_abs()))
}

// Comparisons and predicates.

fn identical(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    Ok(Value::from_bool(args[0].is_identical(&args[1])))
}

fn not_identical(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    Ok(Value::from_bool(!args[0].is_identical(&args[1])))
}

fn equal(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    Ok(Value::from_bool(args[0].is_equal(&args[1])))
}

fn not_equal(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    Ok(Value::from_bool(!args[0].is_equal(&args[1])))
}

fn compare(interp: &mut Interp, args: &[Value], test: fn(i32, i32) -> bool) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    let numbers = interp.fix_args(args)?;
    Ok(Value::from_bool(test(numbers[0], numbers[1])))
}

fn less(interp: &mut Interp, args: &[Value]) -> EvalResult {
    compare(interp, args, |a, b| a < b)
}

fn less_or_equal(interp: &mut Interp, args: &[Value]) -> EvalResult {
    compare(interp, args, |a, b| a <= b)
}

fn greater(interp: &mut Interp, args: &[Value]) -> EvalResult {
    compare(interp, args, |a, b| a > b)
}

fn greater_or_equal(interp: &mut Interp, args: &[Value]) -> EvalResult {
    compare(interp, args, |a, b| a >= b)
}

fn is_zero(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    Ok(Value::from_bool(interp.fix_arg(args, 0)? == 0))
}

fn is_one(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    Ok(Value::from_bool(interp.fix_arg(args, 0)? == 1))
}

fn not(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    Ok(Value::from_bool(!args[0].is_true()))
}

fn type_of(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    Ok(Value::atom(args[0].ty()))
}

// Making structures.

fn list(_interp: &mut Interp, args: &[Value]) -> EvalResult {
    Ok(Value::list(List::from_values(args.iter().cloned())))
}

fn vector(_interp: &mut Interp, args: &[Value]) -> EvalResult {
    Ok(Value::vector(args.to_vec()))
}

/// Evaluates its argument a second time.
fn eval(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    interp.eval_inner(&args[0])
}

// Values of atoms.

fn setg(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    let atom = interp.atom_arg(args, 0)?;
    interp.set_global(atom, args[1].clone());
    Ok(args[1].clone())
}

fn set(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 2, "exactly 2 arguments")?;
    let atom = interp.atom_arg(args, 0)?;
    interp.set_local(atom, args[1].clone());
    Ok(args[1].clone())
}

fn gval(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let atom = interp.atom_arg(args, 0)?;
    match interp.global(atom) {
        Some(value) => Ok(value),
        None => {
            let name = interp.atoms().name(atom).to_owned();
            Err(interp.error(ErrorKind::UnassignedGlobal { name }).into())
        }
    }
}

fn lval(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let atom = interp.atom_arg(args, 0)?;
    match interp.local(atom) {
        Some(value) => Ok(value),
        None => {
            let name = interp.atoms().name(atom).to_owned();
            Err(interp.error(ErrorKind::UnassignedLocal { name }).into())
        }
    }
}

fn is_gassigned(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let atom = interp.atom_arg(args, 0)?;
    Ok(Value::from_bool(interp.global(atom).is_some()))
}

fn is_assigned(interp: &mut Interp, args: &[Value]) -> EvalResult {
    interp.expect_count(args, 1, "exactly 1 argument")?;
    let atom = interp.atom_arg(args, 0)?;
    Ok(Value::from_bool(interp.local(atom).is_some()))
}

// Control. These get their arguments unevaluated.

fn quote(interp: &mut Interp, args: &List) -> EvalResult {
    match (args.first(), args.rest().is_empty()) {
        (Some(value), true) => Ok(value),
        _ => Err(interp.wrong_count("exactly 1 argument", args.len()).into()),
    }
}

/// Goes through the clauses in order. The first one whose first element
/// evaluates to something true wins: the rest of that clause is evaluated
/// and the last value is the result. If nothing wins, the result is false.
fn cond(interp: &mut Interp, args: &List) -> EvalResult {
    if args.is_empty() {
        return Err(interp.wrong_count("at least 1 clause", 0).into());
    }

    for (clause, span) in args.cells() {
        let body = match clause.data() {
            Data::List(body) if clause.ty() == known::LIST && !body.is_empty() => body.clone(),
            _ => return Err(interp.error_at(ErrorKind::BadCondClause, span).into()),
        };

        let mut cells = body.cells();
        let Some((test, test_span)) = cells.next() else {
            return Err(interp.error_at(ErrorKind::BadCondClause, span).into());
        };
        let mut result = interp.eval_at(&test, test_span)?;
        if !result.is_true() {
            continue;
        }
        for (expr, expr_span) in cells {
            result = interp.eval_at(&expr, expr_span)?;
        }
        return Ok(result);
    }

    Ok(Value::falsy())
}

/// Evaluates arguments until one is false and returns that, or the last
/// value if none is. With no arguments, true.
fn and(interp: &mut Interp, args: &List) -> EvalResult {
    let mut result = Value::truth();
    for (expr, span) in args.cells() {
        result = interp.eval_at(&expr, span)?;
        if !result.is_true() {
            break;
        }
    }
    Ok(result)
}

/// Evaluates arguments until one is true and returns that, or the last
/// value if none is. With no arguments, false.
fn or(interp: &mut Interp, args: &List) -> EvalResult {
    let mut result = Value::falsy();
    for (expr, span) in args.cells() {
        result = interp.eval_at(&expr, span)?;
        if result.is_true() {
            break;
        }
    }
    Ok(result)
}
