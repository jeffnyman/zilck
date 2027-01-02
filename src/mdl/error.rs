//! What can go wrong while evaluating.

use thiserror::Error;

use super::value::{FrameId, Value};
use crate::source::Span;

/// An evaluation error and, when it's known, where in the source it
/// happened.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{kind}")]
pub struct MdlError {
    pub kind: ErrorKind,
    pub span: Option<Span>,
}

/// The kinds of evaluation error.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ErrorKind {
    #[error("`{name}` has no global value")]
    UnassignedGlobal { name: String },

    #[error("`{name}` has no local value")]
    UnassignedLocal { name: String },

    #[error("`{name}` can't be called because nothing is assigned to it")]
    UnassignedCall { name: String },

    #[error("a value of type {ty} can't be called")]
    NotApplicable { ty: String },

    #[error("{builtin}: argument {index} should be {expected}, but it's of type {found}")]
    WrongType {
        builtin: &'static str,
        /// Which argument, counting from one.
        index: usize,
        expected: &'static str,
        found: String,
    },

    #[error("{builtin} takes {expected}, but was given {found}")]
    WrongArgCount {
        builtin: &'static str,
        expected: &'static str,
        found: usize,
    },

    #[error("division by zero")]
    DivisionByZero,

    #[error("a COND clause has to be a list with at least one thing in it")]
    BadCondClause,

    #[error("a segment only makes sense inside a list, a vector, or a form's arguments")]
    StraySegment,

    #[error(
        "a `%` form that produces a SPLICE only makes sense inside a structure or at top level"
    )]
    StraySplice,

    #[error("a macro has to hold the function that works out what a call to it stands for")]
    BadMacro,

    #[error(
        "{found} isn't a version of the Z-machine (it can be ZIP, EZIP, XZIP, YZIP, or a number from 3 to 8)"
    )]
    UnknownVersion { found: String },

    #[error("TIME only means something in version 3")]
    TimeNeedsVersion3,

    #[error("{name} isn't something a table can be built with")]
    BadTableFlag { name: String },

    #[error("a table's size has to be a number from 1 to 65535")]
    BadTableSize,

    #[error("there's no file named {name}")]
    FileNotFound { name: String },

    #[error("{name} can't be read: {message}")]
    FileUnreadable { name: String, message: String },

    #[error("{message}")]
    Syntax { message: String },

    #[error("a segment has to produce a list or a vector, not a value of type {ty}")]
    SegmentNotStructured { ty: String },

    #[error("{value} doesn't fit in 32 bits")]
    FixOutOfRange { value: i64 },

    #[error("there's no type named {name}")]
    UnknownType { name: String },

    #[error("a {ty} can't be made out of a value of type {found}")]
    TypeMismatch { ty: String, found: String },

    #[error("this is nested too deeply to evaluate")]
    TooDeep,

    #[error("bad parameter list: {reason}")]
    BadParameters { reason: &'static str },

    #[error("a function needs a parameter list and at least one expression after it")]
    BadFunction,

    #[error("too few arguments in a call to {function}")]
    TooFewArguments { function: String },

    #[error("too many arguments in a call to {function}")]
    TooManyArguments { function: String },

    #[error("`{name}` already has a global value, so it can't be defined again")]
    AlreadyDefined { name: String },

    #[error("{builtin} only works inside a PROG or a REPEAT")]
    NoEnclosingProg { builtin: &'static str },

    #[error("{builtin} was given an activation that isn't running anymore")]
    StaleActivation { builtin: &'static str },

    #[error("{builtin} only works inside a MAPF or a MAPR")]
    NoEnclosingMap { builtin: &'static str },

    #[error("{builtin}: that's past the end of the structure")]
    OutOfRange { builtin: &'static str },

    #[error("there's already a type named {name}")]
    TypeAlreadyDefined { name: String },

    #[error("there's nothing in that string to parse")]
    NothingToParse,

    #[error("that string doesn't parse: {message}")]
    ParseFailed { message: String },
}

/// Why evaluation stopped early. Besides a real error, that can be `RETURN`,
/// `AGAIN`, or one of the `MAPF` escapes on its way out to whatever is going
/// to catch it.
///
/// This is boxed to keep it small. It's the error half of the result of
/// every evaluation, and evaluation nests deeply.
#[derive(Debug)]
pub(super) struct Unwind(Box<Cause>);

#[derive(Debug)]
pub(super) enum Cause {
    Error(MdlError),
    Control {
        kind: Control,
        /// Where it was raised, in case nothing catches it.
        span: Option<Span>,
    },
}

#[derive(Debug)]
pub(super) enum Control {
    /// Leave a `PROG`, `REPEAT`, or function with this value. With no
    /// target, that's the nearest `PROG` or `REPEAT`.
    Return {
        value: Value,
        target: Option<FrameId>,
    },
    /// Start a `PROG`, `REPEAT`, or function body over.
    Again { target: Option<FrameId> },
    /// Hand these values to the `MAPF` or `MAPR` in progress and carry on.
    MapRet(Vec<Value>),
    /// Hand these values over and stop mapping.
    MapStop(Vec<Value>),
    /// Stop mapping at once and make this the result.
    MapLeave(Value),
}

impl From<MdlError> for Unwind {
    fn from(error: MdlError) -> Self {
        Unwind(Box::new(Cause::Error(error)))
    }
}

impl Unwind {
    pub(super) fn control(kind: Control, span: Option<Span>) -> Self {
        Unwind(Box::new(Cause::Control { kind, span }))
    }

    pub(super) fn into_cause(self) -> Cause {
        *self.0
    }

    /// The error this amounts to when nothing caught it.
    pub(super) fn into_error(self) -> MdlError {
        let (kind, span) = match self.into_cause() {
            Cause::Error(error) => return error,
            Cause::Control { kind, span } => (kind, span),
        };
        let kind = match kind {
            Control::Return { target: None, .. } => {
                ErrorKind::NoEnclosingProg { builtin: "RETURN" }
            }
            Control::Return { .. } => ErrorKind::StaleActivation { builtin: "RETURN" },
            Control::Again { target: None } => ErrorKind::NoEnclosingProg { builtin: "AGAIN" },
            Control::Again { .. } => ErrorKind::StaleActivation { builtin: "AGAIN" },
            Control::MapRet(_) => ErrorKind::NoEnclosingMap { builtin: "MAPRET" },
            Control::MapStop(_) => ErrorKind::NoEnclosingMap { builtin: "MAPSTOP" },
            Control::MapLeave(_) => ErrorKind::NoEnclosingMap {
                builtin: "MAPLEAVE",
            },
        };
        MdlError { kind, span }
    }
}
