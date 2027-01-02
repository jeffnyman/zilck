//! Tables: blocks of data in the finished game.

use crate::mdl::Value;
use crate::source::Span;

/// Identifies one table in a [`Context`](super::Context). This is what a
/// value of type `TABLE` holds, so two values are the same table exactly
/// when their ids match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TableId(u32);

impl TableId {
    pub(crate) const fn new(index: u32) -> Self {
        Self(index)
    }

    pub(crate) const fn index(self) -> usize {
        self.0 as usize
    }
}

/// How much room one element takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    Byte,
    Word,
}

/// The switches a table can be built with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TableFlags {
    /// Elements are bytes unless one says otherwise. Without this they're
    /// words.
    pub byte: bool,
    /// The table never changes while the game runs, so it can be kept
    /// where the interpreter doesn't have to save it.
    pub pure: bool,
    /// The table is laid out as a buffer for the interpreter's own word
    /// splitter.
    pub lexv: bool,
    /// Strings in the table are stored as their characters, one per byte.
    pub string: bool,
}

/// One table, as the source described it.
#[derive(Debug, Clone)]
pub struct Table {
    /// The elements as they were given. An element of type `BYTE` takes a
    /// byte whatever the table's flags say.
    pub elements: Vec<Value>,
    /// How many times the elements repeat, for a table made with `ITABLE`.
    /// With no elements at all, that many zeros.
    pub repeat: Option<u32>,
    /// The size of the count stored ahead of the elements, when the table
    /// starts with one.
    pub length_prefix: Option<Width>,
    pub flags: TableFlags,
    pub span: Option<Span>,
}
