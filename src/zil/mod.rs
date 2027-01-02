//! What a ZIL program defines.
//!
//! Evaluating ZIL source doesn't produce a value worth keeping. What it
//! produces is a pile of definitions: routines, globals, constants, tables,
//! and the rest of what a game is made of. Each form that defines something
//! adds it to a [`Context`], and the context is what the rest of the
//! compiler works from.
//!
//! A definition here records what the source said and where it said it.
//! It doesn't say what any of it means. A routine's body is kept exactly as
//! written, with its macros unexpanded, and a global's value can name a
//! routine that hasn't been defined yet. Making sense of that waits until
//! every definition is in.

mod table;
mod version;

use std::collections::HashMap;

pub use table::{Table, TableFlags, TableId, Width};
pub use version::ZVersion;

use crate::mdl::{AtomId, List, Value};
use crate::source::Span;

/// A routine: code that runs in the finished game.
#[derive(Debug, Clone)]
pub struct Routine {
    pub name: AtomId,
    /// The atom that names the routine's activation, when it was given one.
    pub activation: Option<AtomId>,
    /// The parameter list as written.
    pub params: List,
    /// The body as written. Macros in it haven't been expanded.
    pub body: List,
    pub span: Option<Span>,
}

/// A global variable and the value it starts out with.
#[derive(Debug, Clone)]
pub struct Global {
    pub name: AtomId,
    pub value: Value,
    pub span: Option<Span>,
}

/// A name for a value that never changes.
#[derive(Debug, Clone)]
pub struct Constant {
    pub name: AtomId,
    pub value: Value,
    pub span: Option<Span>,
}

/// Which kind of thing a name is defined as, and which one of that kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Definition {
    Routine(usize),
    Global(usize),
    Constant(usize),
}

/// Everything a program has defined so far.
///
/// Routines, globals, and constants share one set of names: a name can be
/// only one of them at a time. Definitions come back out in the order they
/// went in, so that what's generated from them is in a stable order.
#[derive(Debug, Default)]
pub struct Context {
    version: ZVersion,
    time_status: bool,
    names: HashMap<AtomId, Definition>,
    routines: Vec<Routine>,
    globals: Vec<Global>,
    constants: Vec<Constant>,
    tables: Vec<Table>,
}

impl Context {
    pub fn new() -> Self {
        Self::default()
    }

    /// The version of the Z-machine the program is for. Version 3 unless
    /// the program has said otherwise.
    pub fn version(&self) -> ZVersion {
        self.version
    }

    /// Whether the status line shows the time instead of the score.
    pub fn time_status(&self) -> bool {
        self.time_status
    }

    pub fn set_version(&mut self, version: ZVersion, time_status: bool) {
        self.version = version;
        self.time_status = time_status;
    }

    /// What a name is defined as, if it's defined.
    pub fn definition(&self, name: AtomId) -> Option<Definition> {
        self.names.get(&name).copied()
    }

    /// Where a name was defined, if it's defined and the place is known.
    pub fn defined_at(&self, name: AtomId) -> Option<Span> {
        match self.definition(name)? {
            Definition::Routine(index) => self.routines.get(index)?.span,
            Definition::Global(index) => self.globals.get(index)?.span,
            Definition::Constant(index) => self.constants.get(index)?.span,
        }
    }

    /// Defines a routine. If the name was already defined, as anything,
    /// this takes its place.
    pub fn define_routine(&mut self, routine: Routine) {
        let name = routine.name;
        let index = match self.names.get(&name) {
            Some(&Definition::Routine(index)) if index < self.routines.len() => {
                self.routines[index] = routine;
                index
            }
            _ => {
                self.routines.push(routine);
                self.routines.len() - 1
            }
        };
        self.names.insert(name, Definition::Routine(index));
    }

    /// Defines a global. If the name was already defined, as anything, this
    /// takes its place.
    pub fn define_global(&mut self, global: Global) {
        let name = global.name;
        let index = match self.names.get(&name) {
            Some(&Definition::Global(index)) if index < self.globals.len() => {
                self.globals[index] = global;
                index
            }
            _ => {
                self.globals.push(global);
                self.globals.len() - 1
            }
        };
        self.names.insert(name, Definition::Global(index));
    }

    /// Defines a constant. If the name was already defined, as anything,
    /// this takes its place.
    pub fn define_constant(&mut self, constant: Constant) {
        let name = constant.name;
        let index = match self.names.get(&name) {
            Some(&Definition::Constant(index)) if index < self.constants.len() => {
                self.constants[index] = constant;
                index
            }
            _ => {
                self.constants.push(constant);
                self.constants.len() - 1
            }
        };
        self.names.insert(name, Definition::Constant(index));
    }

    /// The routine with this name.
    pub fn routine(&self, name: AtomId) -> Option<&Routine> {
        match self.definition(name)? {
            Definition::Routine(index) => self.routines.get(index),
            _ => None,
        }
    }

    /// The global with this name.
    pub fn global(&self, name: AtomId) -> Option<&Global> {
        match self.definition(name)? {
            Definition::Global(index) => self.globals.get(index),
            _ => None,
        }
    }

    /// The constant with this name.
    pub fn constant(&self, name: AtomId) -> Option<&Constant> {
        match self.definition(name)? {
            Definition::Constant(index) => self.constants.get(index),
            _ => None,
        }
    }

    /// The routines, in the order they were first defined. One whose name
    /// has since been redefined as something else is left out.
    pub fn routines(&self) -> impl Iterator<Item = &Routine> {
        self.routines
            .iter()
            .enumerate()
            .filter(|(index, routine)| {
                self.definition(routine.name) == Some(Definition::Routine(*index))
            })
            .map(|(_, routine)| routine)
    }

    /// The globals, in the order they were first defined.
    pub fn globals(&self) -> impl Iterator<Item = &Global> {
        self.globals
            .iter()
            .enumerate()
            .filter(|(index, global)| {
                self.definition(global.name) == Some(Definition::Global(*index))
            })
            .map(|(_, global)| global)
    }

    /// The constants, in the order they were first defined.
    pub fn constants(&self) -> impl Iterator<Item = &Constant> {
        self.constants
            .iter()
            .enumerate()
            .filter(|(index, constant)| {
                self.definition(constant.name) == Some(Definition::Constant(*index))
            })
            .map(|(_, constant)| constant)
    }

    /// Adds a table and returns the id that values refer to it by.
    ///
    /// Returns `None` if there are more tables than an id can count, which
    /// no real program comes near.
    pub fn add_table(&mut self, table: Table) -> Option<TableId> {
        let id = TableId::new(u32::try_from(self.tables.len()).ok()?);
        self.tables.push(table);
        Some(id)
    }

    pub fn table(&self, id: TableId) -> Option<&Table> {
        self.tables.get(id.index())
    }

    /// Every table, in the order they were made. That includes tables that
    /// nothing ended up referring to.
    pub fn tables(&self) -> impl Iterator<Item = (TableId, &Table)> {
        self.tables
            .iter()
            .enumerate()
            .filter_map(|(index, table)| Some((TableId::new(u32::try_from(index).ok()?), table)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mdl::Interp;

    fn routine(name: AtomId) -> Routine {
        Routine {
            name,
            activation: None,
            params: List::empty(),
            body: List::empty(),
            span: None,
        }
    }

    fn global(name: AtomId, value: i32) -> Global {
        Global {
            name,
            value: Value::fix(value),
            span: None,
        }
    }

    #[test]
    fn a_new_context_is_for_version_3_and_defines_nothing() {
        let context = Context::new();
        assert_eq!(context.version(), ZVersion::V3);
        assert!(!context.time_status());
        assert_eq!(context.routines().count(), 0);
        assert_eq!(context.globals().count(), 0);
        assert_eq!(context.constants().count(), 0);
        assert_eq!(context.tables().count(), 0);
    }

    #[test]
    fn definitions_come_back_in_the_order_they_went_in() {
        let mut interp = Interp::new();
        let names = ["ZEBRA", "APPLE", "MANGO"].map(|name| interp.intern(name));
        let mut context = Context::new();
        for name in names {
            context.define_routine(routine(name));
        }
        let order: Vec<_> = context.routines().map(|routine| routine.name).collect();
        assert_eq!(order, names);
    }

    #[test]
    fn defining_a_name_again_replaces_it_where_it_stood() {
        let mut interp = Interp::new();
        let [first, second] = ["FIRST", "SECOND"].map(|name| interp.intern(name));
        let mut context = Context::new();
        context.define_global(global(first, 1));
        context.define_global(global(second, 2));
        context.define_global(global(first, 3));

        let values: Vec<_> = context
            .globals()
            .map(|global| (global.name, global.value.as_fix()))
            .collect();
        assert_eq!(values, [(first, Some(3)), (second, Some(2))]);
    }

    #[test]
    fn a_name_is_only_one_kind_of_thing_at_a_time() {
        let mut interp = Interp::new();
        let name = interp.intern("THING");
        let mut context = Context::new();
        context.define_global(global(name, 1));
        context.define_routine(routine(name));

        assert_eq!(context.definition(name), Some(Definition::Routine(0)));
        assert!(context.global(name).is_none());
        assert!(context.routine(name).is_some());
        assert_eq!(context.globals().count(), 0);
        assert_eq!(context.routines().count(), 1);
    }
}
