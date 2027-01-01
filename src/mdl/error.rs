//! What can go wrong while evaluating.

use thiserror::Error;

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
}
