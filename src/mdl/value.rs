//! The values the evaluator works with.
//!
//! MDL keeps a value's type separate from the shape of its storage. A `FORM`,
//! a `LIST`, and a `FALSE` are all lists underneath, and the only thing that
//! tells them apart is the type they carry. So a [`Value`] here is a type,
//! named by an atom, plus a [`Data`] payload.

use std::cell::RefCell;
use std::rc::Rc;

use super::atom::{AtomId, known};
use crate::source::Span;

/// Identifies a built-in subroutine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinId(pub(super) u32);

/// The storage shapes a value can have. Every type is built on one of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prim {
    Fix,
    Atom,
    Char,
    String,
    List,
    Vector,
    Builtin,
}

/// The payload of a [`Value`].
#[derive(Debug, Clone)]
pub enum Data {
    Fix(i32),
    Atom(AtomId),
    Char(char),
    String(MdlString),
    List(List),
    Vector(MdlVector),
    Builtin(BuiltinId),
}

/// One MDL value. Cloning is cheap: structures are shared, not copied.
#[derive(Debug, Clone)]
pub struct Value {
    ty: AtomId,
    data: Data,
}

impl Value {
    pub fn fix(value: i32) -> Self {
        Self {
            ty: known::FIX,
            data: Data::Fix(value),
        }
    }

    pub fn atom(atom: AtomId) -> Self {
        Self {
            ty: known::ATOM,
            data: Data::Atom(atom),
        }
    }

    pub fn character(ch: char) -> Self {
        Self {
            ty: known::CHARACTER,
            data: Data::Char(ch),
        }
    }

    pub fn string(text: &str) -> Self {
        Self {
            ty: known::STRING,
            data: Data::String(MdlString::new(text)),
        }
    }

    pub fn list(list: List) -> Self {
        Self {
            ty: known::LIST,
            data: Data::List(list),
        }
    }

    pub fn form(list: List) -> Self {
        Self {
            ty: known::FORM,
            data: Data::List(list),
        }
    }

    pub fn vector(items: Vec<Value>) -> Self {
        Self {
            ty: known::VECTOR,
            data: Data::Vector(MdlVector::new(items)),
        }
    }

    pub(super) fn builtin(id: BuiltinId, ty: AtomId) -> Self {
        Self {
            ty,
            data: Data::Builtin(id),
        }
    }

    /// The false value: a `FALSE` with nothing in it.
    pub fn falsy() -> Self {
        Self {
            ty: known::FALSE,
            data: Data::List(List::empty()),
        }
    }

    /// The customary true value: the atom `T`.
    pub fn truth() -> Self {
        Self::atom(known::T)
    }

    /// `T` or the false value, for predicates.
    pub fn from_bool(value: bool) -> Self {
        if value { Self::truth() } else { Self::falsy() }
    }

    /// The same data under a different type. The caller is responsible for
    /// the type being built on the right kind of storage.
    pub(super) fn with_type(self, ty: AtomId) -> Self {
        Self { ty, ..self }
    }

    /// The atom naming this value's type.
    pub fn ty(&self) -> AtomId {
        self.ty
    }

    pub fn data(&self) -> &Data {
        &self.data
    }

    /// The storage shape underneath this value.
    pub fn prim(&self) -> Prim {
        match self.data {
            Data::Fix(_) => Prim::Fix,
            Data::Atom(_) => Prim::Atom,
            Data::Char(_) => Prim::Char,
            Data::String(_) => Prim::String,
            Data::List(_) => Prim::List,
            Data::Vector(_) => Prim::Vector,
            Data::Builtin(_) => Prim::Builtin,
        }
    }

    /// Everything is true except a value of type `FALSE`.
    pub fn is_true(&self) -> bool {
        self.ty != known::FALSE
    }

    /// The number, if this is a `FIX`.
    pub fn as_fix(&self) -> Option<i32> {
        match self.data {
            Data::Fix(value) if self.ty == known::FIX => Some(value),
            _ => None,
        }
    }

    /// The atom, if this is an `ATOM`.
    pub fn as_atom(&self) -> Option<AtomId> {
        match self.data {
            Data::Atom(atom) if self.ty == known::ATOM => Some(atom),
            _ => None,
        }
    }

    /// Whether two values are the very same object, which is what `==?`
    /// asks. Numbers, atoms, characters, and strings compare by value.
    /// Lists and vectors are only the same if they share storage.
    ///
    /// Strings comparing by value is ZILF's behavior, not MDL's.
    pub fn is_identical(&self, other: &Value) -> bool {
        if self.ty != other.ty {
            return false;
        }
        match (&self.data, &other.data) {
            (Data::Fix(a), Data::Fix(b)) => a == b,
            (Data::Atom(a), Data::Atom(b)) => a == b,
            (Data::Char(a), Data::Char(b)) => a == b,
            (Data::String(a), Data::String(b)) => a.text() == b.text(),
            (Data::List(a), Data::List(b)) => a.ptr_eq(b),
            (Data::Vector(a), Data::Vector(b)) => a.ptr_eq(b),
            (Data::Builtin(a), Data::Builtin(b)) => a == b,
            _ => false,
        }
    }

    /// Whether two values have the same type and the same contents, which is
    /// what `=?` asks.
    pub fn is_equal(&self, other: &Value) -> bool {
        if self.ty != other.ty {
            return false;
        }
        match (&self.data, &other.data) {
            (Data::List(a), Data::List(b)) => {
                a.ptr_eq(b) || {
                    let mut left = a.iter();
                    let mut right = b.iter();
                    loop {
                        match (left.next(), right.next()) {
                            (None, None) => break true,
                            (Some(x), Some(y)) if x.is_equal(&y) => {}
                            _ => break false,
                        }
                    }
                }
            }
            (Data::Vector(a), Data::Vector(b)) => {
                a.ptr_eq(b) || {
                    let left = a.to_vec();
                    let right = b.to_vec();
                    left.len() == right.len() && left.iter().zip(&right).all(|(x, y)| x.is_equal(y))
                }
            }
            _ => self.is_identical(other),
        }
    }
}

/// A string value.
#[derive(Debug, Clone)]
pub struct MdlString(Rc<str>);

impl MdlString {
    pub fn new(text: &str) -> Self {
        Self(Rc::from(text))
    }

    pub fn text(&self) -> &str {
        &self.0
    }
}

/// A vector value. Clones share the same elements.
#[derive(Debug, Clone)]
pub struct MdlVector(Rc<RefCell<Vec<Value>>>);

impl MdlVector {
    pub fn new(items: Vec<Value>) -> Self {
        Self(Rc::new(RefCell::new(items)))
    }

    /// A copy of the elements as they are right now.
    pub fn to_vec(&self) -> Vec<Value> {
        self.0.borrow().clone()
    }

    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn ptr_eq(&self, other: &MdlVector) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// A linked list of values. Clones, and the rest of a list, share cells with
/// the original, so a change made through one is seen through the others.
#[derive(Debug, Clone, Default)]
pub struct List(Option<Rc<Cons>>);

#[derive(Debug)]
struct Cons {
    first: RefCell<Value>,
    rest: RefCell<List>,
    /// Where in the source the element in this cell came from, if it came
    /// from source at all.
    span: Option<Span>,
}

impl List {
    pub fn empty() -> Self {
        Self(None)
    }

    /// Builds a list from elements and the source span of each.
    pub fn from_cells(cells: Vec<(Value, Option<Span>)>) -> Self {
        let mut list = List::empty();
        for (value, span) in cells.into_iter().rev() {
            list = List(Some(Rc::new(Cons {
                first: RefCell::new(value),
                rest: RefCell::new(list),
                span,
            })));
        }
        list
    }

    /// Builds a list from elements that didn't come from source.
    pub fn from_values(values: impl IntoIterator<Item = Value>) -> Self {
        Self::from_cells(values.into_iter().map(|value| (value, None)).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// The first element, if the list has one.
    pub fn first(&self) -> Option<Value> {
        self.0.as_ref().map(|cons| cons.first.borrow().clone())
    }

    /// The list without its first element. The rest of an empty list is
    /// empty.
    pub fn rest(&self) -> List {
        self.0
            .as_ref()
            .map_or_else(List::empty, |cons| cons.rest.borrow().clone())
    }

    pub fn len(&self) -> usize {
        self.iter().count()
    }

    /// Whether two lists start at the same cell. Two empty lists count as
    /// the same.
    pub fn ptr_eq(&self, other: &List) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Walks the elements.
    pub fn iter(&self) -> impl Iterator<Item = Value> + use<> {
        self.cells().map(|(value, _)| value)
    }

    /// Walks the elements along with the source span of each.
    pub fn cells(&self) -> Cells {
        Cells(self.0.clone())
    }
}

impl Drop for List {
    /// Frees a long list cell by cell. Left to the default, dropping would
    /// recurse once per cell and a long enough list would overflow the stack.
    fn drop(&mut self) {
        let mut next = self.0.take();
        while let Some(cell) = next {
            match Rc::try_unwrap(cell) {
                Ok(cons) => {
                    let mut rest = cons.rest.into_inner();
                    next = rest.0.take();
                }
                // Someone else still holds this cell, so it stays.
                Err(_) => break,
            }
        }
    }
}

/// An iterator over a list's elements and their source spans.
#[derive(Debug)]
pub struct Cells(Option<Rc<Cons>>);

impl Iterator for Cells {
    type Item = (Value, Option<Span>);

    fn next(&mut self) -> Option<Self::Item> {
        let cons = self.0.take()?;
        let item = (cons.first.borrow().clone(), cons.span);
        self.0 = cons.rest.borrow().0.clone();
        Some(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(list: &List) -> Vec<i32> {
        list.iter().filter_map(|value| value.as_fix()).collect()
    }

    #[test]
    fn a_list_keeps_its_elements_in_order() {
        let list = List::from_values([Value::fix(1), Value::fix(2), Value::fix(3)]);

        assert_eq!(numbers(&list), [1, 2, 3]);
        assert_eq!(list.len(), 3);
        assert!(!list.is_empty());
    }

    #[test]
    fn the_rest_of_a_list_shares_cells_with_it() {
        let list = List::from_values([Value::fix(1), Value::fix(2), Value::fix(3)]);
        let rest = list.rest();

        assert_eq!(numbers(&rest), [2, 3]);
        assert!(rest.ptr_eq(&list.rest()));
        assert!(!rest.ptr_eq(&list));
    }

    #[test]
    fn an_empty_list_has_no_first_and_an_empty_rest() {
        let list = List::empty();

        assert!(list.first().is_none());
        assert!(list.rest().is_empty());
        assert!(list.ptr_eq(&List::empty()));
    }

    #[test]
    fn cells_remember_where_their_elements_came_from() {
        let span = Span::new(crate::source::FileId::new(0), 3, 4);
        let list = List::from_cells(vec![(Value::fix(1), Some(span)), (Value::fix(2), None)]);
        let spans: Vec<_> = list.cells().map(|(_, span)| span).collect();

        assert_eq!(spans, [Some(span), None]);
    }

    #[test]
    fn a_very_long_list_can_be_dropped() {
        let list = List::from_values((0..500_000).map(Value::fix));

        assert_eq!(list.len(), 500_000);
        drop(list);
    }

    #[test]
    fn dropping_a_list_leaves_a_shared_tail_alone() {
        let list = List::from_values([Value::fix(1), Value::fix(2), Value::fix(3)]);
        let tail = list.rest();
        drop(list);

        assert_eq!(numbers(&tail), [2, 3]);
    }

    #[test]
    fn only_a_false_is_false() {
        assert!(!Value::falsy().is_true());
        assert!(Value::truth().is_true());
        assert!(Value::fix(0).is_true());
        assert!(Value::list(List::empty()).is_true());
    }

    #[test]
    fn a_value_knows_the_shape_of_its_storage() {
        assert_eq!(Value::fix(1).prim(), Prim::Fix);
        assert_eq!(Value::falsy().prim(), Prim::List);
        assert_eq!(Value::form(List::empty()).prim(), Prim::List);
        assert_eq!(Value::vector(vec![]).prim(), Prim::Vector);
        assert_eq!(Value::string("x").prim(), Prim::String);
    }

    #[test]
    fn retyped_values_are_not_mistaken_for_the_plain_kind() {
        let odd = Value::fix(5).with_type(known::DECL);

        assert_eq!(odd.as_fix(), None);
        assert!(!odd.is_equal(&Value::fix(5)));
    }

    #[test]
    fn equal_structures_are_equal_but_not_identical() {
        let a = Value::list(List::from_values([Value::fix(1), Value::string("x")]));
        let b = Value::list(List::from_values([Value::fix(1), Value::string("x")]));

        assert!(a.is_equal(&b));
        assert!(!a.is_identical(&b));
        assert!(a.is_identical(&a.clone()));
    }

    #[test]
    fn a_list_and_a_form_with_the_same_contents_are_not_equal() {
        let list = Value::list(List::from_values([Value::fix(1)]));
        let form = Value::form(List::from_values([Value::fix(1)]));

        assert!(!list.is_equal(&form));
    }

    #[test]
    fn vectors_compare_by_contents_for_equality() {
        let a = Value::vector(vec![Value::fix(1), Value::fix(2)]);
        let b = Value::vector(vec![Value::fix(1), Value::fix(2)]);
        let c = Value::vector(vec![Value::fix(1)]);

        assert!(a.is_equal(&b));
        assert!(!a.is_identical(&b));
        assert!(!a.is_equal(&c));
    }
}
