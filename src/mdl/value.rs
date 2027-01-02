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
use crate::zil::TableId;

/// Identifies a built-in subroutine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinId(pub(super) u32);

/// Identifies one running `PROG`, `REPEAT`, or function call, so `RETURN`
/// and `AGAIN` can name the one they mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameId(pub(super) u64);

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
    Frame,
    Table,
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
    Frame(FrameId),
    Table(TableId),
}

/// One MDL value. Cloning is cheap: structures are shared, not copied.
#[derive(Debug, Clone)]
pub struct Value {
    ty: AtomId,
    data: Data,
    /// Whether this is the result of a macro that asked for its elements to
    /// be spliced into whatever the macro call was sitting in.
    splices: bool,
}

impl Value {
    pub fn fix(value: i32) -> Self {
        Self {
            ty: known::FIX,
            data: Data::Fix(value),
            splices: false,
        }
    }

    pub fn atom(atom: AtomId) -> Self {
        Self {
            ty: known::ATOM,
            data: Data::Atom(atom),
            splices: false,
        }
    }

    pub fn character(ch: char) -> Self {
        Self {
            ty: known::CHARACTER,
            data: Data::Char(ch),
            splices: false,
        }
    }

    pub fn string(text: &str) -> Self {
        Self {
            ty: known::STRING,
            data: Data::String(MdlString::new(text)),
            splices: false,
        }
    }

    pub fn list(list: List) -> Self {
        Self {
            ty: known::LIST,
            data: Data::List(list),
            splices: false,
        }
    }

    pub fn form(list: List) -> Self {
        Self {
            ty: known::FORM,
            data: Data::List(list),
            splices: false,
        }
    }

    pub fn vector(items: Vec<Value>) -> Self {
        Self {
            ty: known::VECTOR,
            data: Data::Vector(MdlVector::new(items)),
            splices: false,
        }
    }

    /// A string that shares its text with another.
    pub(super) fn from_string(text: MdlString) -> Self {
        Self {
            ty: known::STRING,
            data: Data::String(text),
            splices: false,
        }
    }

    /// A vector that shares its elements with another.
    pub(super) fn from_vector(vector: MdlVector) -> Self {
        Self {
            ty: known::VECTOR,
            data: Data::Vector(vector),
            splices: false,
        }
    }

    pub(super) fn builtin(id: BuiltinId, ty: AtomId) -> Self {
        Self {
            ty,
            data: Data::Builtin(id),
            splices: false,
        }
    }

    /// A function: a list holding its parameter list and then its body.
    pub(super) fn function(list: List) -> Self {
        Self {
            ty: known::FUNCTION,
            data: Data::List(list),
            splices: false,
        }
    }

    pub(super) fn activation(frame: FrameId) -> Self {
        Self {
            ty: known::ACTIVATION,
            data: Data::Frame(frame),
            splices: false,
        }
    }

    /// A table, which lives with the program's other definitions. The
    /// value only says which one.
    pub(super) fn table(id: TableId) -> Self {
        Self {
            ty: known::TABLE,
            data: Data::Table(id),
            splices: false,
        }
    }

    /// The false value: a `FALSE` with nothing in it.
    pub fn falsy() -> Self {
        Self {
            ty: known::FALSE,
            data: Data::List(List::empty()),
            splices: false,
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
        Self {
            ty,
            data: self.data,
            splices: false,
        }
    }

    /// A macro: a list holding the one thing that gets applied to work out
    /// what a call to the macro stands for.
    pub(super) fn macro_of(function: Value) -> Self {
        Self {
            ty: known::MACRO,
            data: Data::List(List::from_values(vec![function])),
            splices: false,
        }
    }

    /// A `SPLICE` that a macro returned. Unlike one made any other way, its
    /// elements take its place when it turns up as an argument or as an
    /// element of a list or vector being evaluated.
    pub(super) fn splicing(list: List) -> Self {
        Self {
            ty: known::SPLICE,
            data: Data::List(list),
            splices: true,
        }
    }

    /// The elements to splice in, if this came back from a macro as a
    /// `SPLICE`.
    pub(super) fn as_splicing(&self) -> Option<&List> {
        match &self.data {
            Data::List(list) if self.splices => Some(list),
            _ => None,
        }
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
            Data::Frame(_) => Prim::Frame,
            Data::Table(_) => Prim::Table,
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

    /// The string, if this is a `STRING`.
    pub fn as_string(&self) -> Option<&MdlString> {
        match &self.data {
            Data::String(text) if self.ty == known::STRING => Some(text),
            _ => None,
        }
    }

    /// The elements, if this is a `LIST`.
    pub fn as_list(&self) -> Option<&List> {
        match &self.data {
            Data::List(list) if self.ty == known::LIST => Some(list),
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
            (Data::String(a), Data::String(b)) => a.same_text(b),
            (Data::List(a), Data::List(b)) => a.ptr_eq(b),
            (Data::Vector(a), Data::Vector(b)) => a.ptr_eq(b),
            (Data::Builtin(a), Data::Builtin(b)) => a == b,
            (Data::Frame(a), Data::Frame(b)) => a == b,
            (Data::Table(a), Data::Table(b)) => a == b,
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

/// A string value. Clones, and the rest of a string, share the same
/// characters, so a change made through one is seen through the others.
#[derive(Debug, Clone)]
pub struct MdlString {
    chars: Rc<RefCell<Vec<char>>>,
    /// Where this string starts within the shared characters.
    start: usize,
}

impl MdlString {
    pub fn new(text: &str) -> Self {
        Self {
            chars: Rc::new(RefCell::new(text.chars().collect())),
            start: 0,
        }
    }

    /// A copy of the text as it is right now.
    pub fn text(&self) -> String {
        self.chars.borrow().iter().skip(self.start).collect()
    }

    pub fn len(&self) -> usize {
        self.chars.borrow().len().saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The character at an index, counting from zero.
    pub fn get(&self, index: usize) -> Option<char> {
        self.chars.borrow().get(self.start + index).copied()
    }

    /// The first character, if the string has one.
    pub fn first(&self) -> Option<char> {
        self.get(0)
    }

    /// Replaces the character at an index, counting from zero. Returns
    /// false if the string isn't that long.
    pub fn put(&self, index: usize, ch: char) -> bool {
        match self.chars.borrow_mut().get_mut(self.start + index) {
            Some(slot) => {
                *slot = ch;
                true
            }
            None => false,
        }
    }

    /// The string without its first `count` characters, if it has that
    /// many.
    pub fn rest_by(&self, count: usize) -> Option<MdlString> {
        (count <= self.len()).then(|| Self {
            chars: Rc::clone(&self.chars),
            start: self.start + count,
        })
    }

    /// The string without its first character. The rest of an empty string
    /// is empty.
    pub fn rest(&self) -> MdlString {
        self.rest_by(1).unwrap_or_else(|| self.clone())
    }

    /// The string with `count` of the characters before it put back, if
    /// there are that many.
    pub fn back(&self, count: usize) -> Option<MdlString> {
        Some(Self {
            chars: Rc::clone(&self.chars),
            start: self.start.checked_sub(count)?,
        })
    }

    /// Whether two strings have the same text.
    pub fn same_text(&self, other: &MdlString) -> bool {
        let (left, right) = (self.chars.borrow(), other.chars.borrow());
        left.get(self.start..) == right.get(other.start..)
    }
}

/// A vector value. Clones, and the rest of a vector, share the same
/// elements.
#[derive(Debug, Clone)]
pub struct MdlVector {
    items: Rc<RefCell<Vec<Value>>>,
    /// Where this vector starts within the shared elements.
    start: usize,
}

impl MdlVector {
    pub fn new(items: Vec<Value>) -> Self {
        Self {
            items: Rc::new(RefCell::new(items)),
            start: 0,
        }
    }

    /// A copy of the elements as they are right now.
    pub fn to_vec(&self) -> Vec<Value> {
        self.items
            .borrow()
            .get(self.start..)
            .map_or_else(Vec::new, <[Value]>::to_vec)
    }

    pub fn len(&self) -> usize {
        self.items.borrow().len().saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The element at an index, counting from zero.
    pub fn get(&self, index: usize) -> Option<Value> {
        self.items.borrow().get(self.start + index).cloned()
    }

    /// The first element, if the vector has one.
    pub fn first(&self) -> Option<Value> {
        self.get(0)
    }

    /// Replaces the element at an index, counting from zero. Returns false
    /// if the vector isn't that long.
    pub fn put(&self, index: usize, value: Value) -> bool {
        // The old element is dropped after the borrow ends, in case
        // dropping it reaches back into this vector.
        let old = match self.items.borrow_mut().get_mut(self.start + index) {
            Some(slot) => std::mem::replace(slot, value),
            None => return false,
        };
        drop(old);
        true
    }

    /// The vector without its first `count` elements, if it has that many.
    pub fn rest_by(&self, count: usize) -> Option<MdlVector> {
        (count <= self.len()).then(|| Self {
            items: Rc::clone(&self.items),
            start: self.start + count,
        })
    }

    /// The vector without its first element. The rest of an empty vector is
    /// empty.
    pub fn rest(&self) -> MdlVector {
        self.rest_by(1).unwrap_or_else(|| self.clone())
    }

    /// The vector with `count` of the elements before it put back, if there
    /// are that many.
    pub fn back(&self, count: usize) -> Option<MdlVector> {
        Some(Self {
            items: Rc::clone(&self.items),
            start: self.start.checked_sub(count)?,
        })
    }

    pub fn ptr_eq(&self, other: &MdlVector) -> bool {
        Rc::ptr_eq(&self.items, &other.items) && self.start == other.start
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

    /// The list without its first `count` elements, if it has that many.
    pub fn rest_by(&self, count: usize) -> Option<List> {
        let mut list = self.clone();
        for _ in 0..count {
            if list.is_empty() {
                return None;
            }
            list = list.rest();
        }
        Some(list)
    }

    /// Replaces the first element. Returns false if the list is empty.
    pub fn put_first(&self, value: Value) -> bool {
        match &self.0 {
            Some(cons) => {
                // Dropped after the borrow ends, in case dropping it
                // reaches back into this cell.
                let old = cons.first.replace(value);
                drop(old);
                true
            }
            None => false,
        }
    }

    /// Replaces everything after the first element. Returns false if the
    /// list is empty.
    pub fn put_rest(&self, rest: List) -> bool {
        match &self.0 {
            Some(cons) => {
                let old = cons.rest.replace(rest);
                drop(old);
                true
            }
            None => false,
        }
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
    fn the_rest_of_a_vector_shares_elements_with_it() {
        let vector = MdlVector::new(vec![Value::fix(1), Value::fix(2)]);
        let rest = vector.rest();

        assert_eq!(rest.len(), 1);
        assert_eq!(rest.first().and_then(|value| value.as_fix()), Some(2));
        assert!(rest.ptr_eq(&vector.rest()));
        assert!(!rest.ptr_eq(&vector));
        assert!(rest.rest().is_empty());
        assert!(rest.rest().rest().is_empty());
    }

    #[test]
    fn the_rest_of_a_string_drops_one_character() {
        let text = MdlString::new("\u{e9}ab");

        assert_eq!(text.first(), Some('\u{e9}'));
        assert_eq!(text.rest().text(), "ab");
        assert_eq!(text.rest().rest().rest().text(), "");
        assert!(text.rest().rest().rest().rest().is_empty());
    }

    #[test]
    fn a_change_to_a_structure_shows_through_everything_sharing_it() {
        let list = List::from_values([Value::fix(1), Value::fix(2), Value::fix(3)]);
        let tail = list.rest();
        assert!(tail.put_first(Value::fix(9)));
        assert!(list.put_rest(List::from_values([Value::fix(7)])));
        assert_eq!(numbers(&tail), [9, 3]);
        assert_eq!(numbers(&list), [1, 7]);
        assert!(!List::empty().put_first(Value::fix(1)));
        assert!(!List::empty().put_rest(List::empty()));

        let vector = MdlVector::new(vec![Value::fix(1), Value::fix(2)]);
        assert!(vector.rest().put(0, Value::fix(9)));
        assert_eq!(vector.get(1).and_then(|value| value.as_fix()), Some(9));
        assert!(!vector.put(2, Value::fix(0)));

        let text = MdlString::new("abc");
        assert!(text.rest().put(0, 'x'));
        assert_eq!(text.text(), "axc");
        assert!(!text.put(3, 'z'));
    }

    #[test]
    fn stepping_back_undoes_a_rest() {
        let vector = MdlVector::new(vec![Value::fix(1), Value::fix(2), Value::fix(3)]);
        let rest = vector.rest_by(2).expect("the vector has two elements");

        assert_eq!(rest.len(), 1);
        assert!(rest.back(2).is_some_and(|whole| whole.ptr_eq(&vector)));
        assert!(rest.back(3).is_none());
        assert!(vector.rest_by(4).is_none());

        let text = MdlString::new("abc");
        let rest = text.rest_by(2).expect("the string has two characters");
        assert_eq!(rest.back(1).map(|text| text.text()).as_deref(), Some("bc"));
        assert!(text.rest_by(3).is_some_and(|rest| rest.is_empty()));
        assert!(text.rest_by(4).is_none());
    }

    #[test]
    fn the_rest_of_a_list_by_a_count() {
        let list = List::from_values([Value::fix(1), Value::fix(2)]);

        assert_eq!(list.rest_by(0).map(|rest| numbers(&rest)), Some(vec![1, 2]));
        assert!(list.rest_by(2).is_some_and(|rest| rest.is_empty()));
        assert!(list.rest_by(3).is_none());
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
