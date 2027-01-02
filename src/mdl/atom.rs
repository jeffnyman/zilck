//! Atoms and the table that interns them.

use std::collections::HashMap;

use super::value::Value;

/// Identifies an atom in an [`AtomTable`].
///
/// Two atoms are the same atom exactly when their ids are equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AtomId(u32);

/// Declares the atoms the evaluator needs to know by name. They're interned
/// in this order when a table is created, so their ids are fixed and can be
/// constants.
macro_rules! known_atoms {
    ($($konst:ident = $name:literal,)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[repr(u32)]
        enum Index { $($konst,)* }

        /// Atoms with fixed ids: the built-in type names and a few others
        /// the evaluator refers to directly.
        pub mod known {
            use super::{AtomId, Index};
            $(pub const $konst: AtomId = AtomId(Index::$konst as u32);)*
        }

        const KNOWN_NAMES: &[&str] = &[$($name,)*];
    };
}

known_atoms! {
    FIX = "FIX",
    ATOM = "ATOM",
    CHARACTER = "CHARACTER",
    STRING = "STRING",
    LIST = "LIST",
    FORM = "FORM",
    FALSE = "FALSE",
    SEGMENT = "SEGMENT",
    VECTOR = "VECTOR",
    SUBR = "SUBR",
    FSUBR = "FSUBR",
    DECL = "DECL",
    SPLICE = "SPLICE",
    T = "T",
    LVAL = "LVAL",
    GVAL = "GVAL",
    QUOTE = "QUOTE",
    FUNCTION = "FUNCTION",
    ACTIVATION = "ACTIVATION",
    MACRO = "MACRO",
    TABLE = "TABLE",
    BYTE = "BYTE",
    CONSTANT = "CONSTANT",
    GLOBAL = "GLOBAL",
    REDEFINE = "REDEFINE",
    ZILCH = "ZILCH",
}

#[derive(Debug)]
struct AtomData {
    name: String,
    global: Option<Value>,
}

/// Every atom the evaluator has seen, along with each one's global value.
#[derive(Debug)]
pub struct AtomTable {
    atoms: Vec<AtomData>,
    by_name: HashMap<String, AtomId>,
}

impl AtomTable {
    pub fn new() -> Self {
        let mut table = Self {
            atoms: Vec::new(),
            by_name: HashMap::new(),
        };
        for name in KNOWN_NAMES {
            table.intern(name);
        }
        table
    }

    /// Returns the atom with this name, creating it if it's new.
    pub fn intern(&mut self, name: &str) -> AtomId {
        if let Some(&id) = self.by_name.get(name) {
            return id;
        }
        let id = AtomId(u32::try_from(self.atoms.len()).unwrap_or(u32::MAX));
        self.atoms.push(AtomData {
            name: name.to_owned(),
            global: None,
        });
        self.by_name.insert(name.to_owned(), id);
        id
    }

    /// Returns the atom with this name if there is one.
    pub fn lookup(&self, name: &str) -> Option<AtomId> {
        self.by_name.get(name).copied()
    }

    /// The name of an atom.
    pub fn name(&self, atom: AtomId) -> &str {
        self.atoms
            .get(atom.0 as usize)
            .map_or("?", |data| data.name.as_str())
    }

    /// The global value of an atom, if it has one.
    pub fn global(&self, atom: AtomId) -> Option<&Value> {
        self.atoms.get(atom.0 as usize)?.global.as_ref()
    }

    /// Gives an atom a global value.
    pub fn set_global(&mut self, atom: AtomId, value: Value) {
        if let Some(data) = self.atoms.get_mut(atom.0 as usize) {
            data.global = Some(value);
        }
    }
}

impl Default for AtomTable {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interning_the_same_name_twice_gives_the_same_atom() {
        let mut atoms = AtomTable::new();
        let first = atoms.intern("LANTERN");
        let second = atoms.intern("LANTERN");

        assert_eq!(first, second);
        assert_ne!(first, atoms.intern("SWORD"));
        assert_eq!(atoms.name(first), "LANTERN");
    }

    #[test]
    fn names_are_case_sensitive() {
        let mut atoms = AtomTable::new();

        assert_ne!(atoms.intern("Foo"), atoms.intern("FOO"));
    }

    #[test]
    fn known_atoms_are_there_from_the_start() {
        let atoms = AtomTable::new();

        assert_eq!(atoms.lookup("FIX"), Some(known::FIX));
        assert_eq!(atoms.lookup("QUOTE"), Some(known::QUOTE));
        assert_eq!(atoms.name(known::FALSE), "FALSE");
        assert_eq!(atoms.lookup("NOT-SEEN-YET"), None);
    }

    #[test]
    fn an_atom_has_no_global_value_until_it_is_given_one() {
        let mut atoms = AtomTable::new();
        let score = atoms.intern("SCORE");

        assert!(atoms.global(score).is_none());
        atoms.set_global(score, Value::fix(350));
        assert_eq!(atoms.global(score).and_then(Value::as_fix), Some(350));
    }
}
