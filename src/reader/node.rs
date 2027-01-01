//! The syntax tree the reader produces.
//!
//! This is syntax and nothing more. Prefixes like `.X` and `,X` stay as they
//! were written, comments stay in the tree, and `%` forms are recorded, not
//! evaluated. Turning this into values is the evaluator's job.

use std::fmt;

use super::lexer::{looks_like_number, needs_escape};
use crate::source::Span;

/// One object read from source, and where it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub kind: NodeKind,
    pub span: Span,
}

impl Node {
    pub fn new(kind: NodeKind, span: Span) -> Self {
        Self { kind, span }
    }

    /// Whether this node is a `;` comment.
    pub fn is_comment(&self) -> bool {
        matches!(self.kind, NodeKind::Comment(_))
    }
}

/// What kind of object a [`Node`] is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    /// An atom, with any backslash escapes already resolved.
    Atom(String),
    Number(i64),
    /// A string, without its quotes and with escapes resolved.
    String(String),
    /// A character literal, written `!\A`.
    Char(char),
    /// `<...>`. An empty form, `<>`, is how ZIL writes false.
    Form(Vec<Node>),
    /// `(...)`
    List(Vec<Node>),
    /// `[...]`
    Vector(Vec<Node>),
    /// `![...!]`
    UVector(Vec<Node>),
    /// `.X`, the local value of something.
    Lval(Box<Node>),
    /// `,X`, the global value of something.
    Gval(Box<Node>),
    /// `'X`, something quoted.
    Quote(Box<Node>),
    /// `!<...>`, `!.X`, `!,X`, or `!'X`: a form, local value, global value,
    /// or quoted object whose result is spliced into the structure around
    /// it.
    Segment(Box<Node>),
    /// `#TYPE value`
    Typed {
        ty: String,
        ty_span: Span,
        value: Box<Node>,
    },
    /// `%form` or `%%form`: evaluate at read time. With `discard` set (the
    /// `%%` spelling) the result is thrown away.
    ReadMacro {
        discard: bool,
        form: Box<Node>,
    },
    /// `;form`: whatever follows the semicolon, commented out.
    Comment(Box<Node>),
}

impl fmt::Display for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            NodeKind::Atom(name) => write_atom(f, name),
            NodeKind::Number(value) => write!(f, "{value}"),
            NodeKind::String(text) => write_string(f, text),
            NodeKind::Char(ch) => write!(f, "!\\{ch}"),
            NodeKind::Form(items) => write_sequence(f, "<", items, ">"),
            NodeKind::List(items) => write_sequence(f, "(", items, ")"),
            NodeKind::Vector(items) => write_sequence(f, "[", items, "]"),
            NodeKind::UVector(items) => write_sequence(f, "![", items, "!]"),
            NodeKind::Lval(inner) => write!(f, ".{inner}"),
            NodeKind::Gval(inner) => write!(f, ",{inner}"),
            NodeKind::Quote(inner) => write!(f, "'{inner}"),
            NodeKind::Segment(inner) => write!(f, "!{inner}"),
            NodeKind::Typed { ty, value, .. } => {
                f.write_str("#")?;
                write_atom(f, ty)?;
                write!(f, " {value}")
            }
            NodeKind::ReadMacro { discard, form } => {
                f.write_str(if *discard { "%%" } else { "%" })?;
                write!(f, "{form}")
            }
            NodeKind::Comment(inner) => write!(f, ";{inner}"),
        }
    }
}

fn write_sequence(
    f: &mut fmt::Formatter<'_>,
    open: &str,
    items: &[Node],
    close: &str,
) -> fmt::Result {
    f.write_str(open)?;
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            f.write_str(" ")?;
        }
        write!(f, "{item}")?;
    }
    f.write_str(close)
}

/// Writes a string the way it would be typed: quoted, with escapes.
pub(crate) fn write_string(f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
    f.write_str("\"")?;
    for ch in text.chars() {
        if ch == '"' || ch == '\\' {
            f.write_str("\\")?;
        }
        write!(f, "{ch}")?;
    }
    f.write_str("\"")
}

/// Writes an atom's name with whatever backslashes it needs to read back as
/// the same atom.
pub(crate) fn write_atom(f: &mut fmt::Formatter<'_>, name: &str) -> fmt::Result {
    let number_like = looks_like_number(name);
    let mut chars = name.chars().peekable();
    let mut is_first = true;

    while let Some(ch) = chars.next() {
        if needs_escape(ch, is_first, chars.peek().copied()) || (is_first && number_like) {
            f.write_str("\\")?;
        }
        write!(f, "{ch}")?;
        is_first = false;
    }
    Ok(())
}
