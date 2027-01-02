//! The compile-time evaluator.
//!
//! ZIL source is a program that runs while it's being compiled. Top-level
//! forms are evaluated one after another in a small dialect of MDL, and the
//! definitions a game is made of fall out of that as side effects. This
//! module is that evaluator. It knows nothing about the Z-machine.
//!
//! Where MDL and ZILF disagree, this follows ZILF, since ZILF is what ZIL
//! authors actually run today. The tests say so wherever that comes up.

mod atom;
mod builtins;
mod control;
mod define;
mod error;
mod function;
mod load;
mod macros;
mod print;
mod structure;
mod types;
mod value;

use std::collections::HashMap;
use std::fmt;

pub use atom::{AtomId, AtomTable, known};
pub use error::{ErrorKind, MdlError};
pub use value::{BuiltinId, Data, FrameId, List, MdlString, MdlVector, Prim, Value};

use crate::zil::{TableId, Width};

use error::Unwind;
use function::Args;

use crate::files::{FileAccess, MemoryFiles};
use crate::reader::{Node, NodeKind, write_atom, write_string};
use crate::source::{SourceMap, Span};
use crate::zil::Context;

/// How much stack evaluation can use before giving up, unless told
/// otherwise. See [`Interp::set_stack_budget`].
const DEFAULT_STACK_BUDGET: usize = 1024 * 1024;

/// Roughly where the stack is right now, as an address.
#[inline(never)]
fn stack_position() -> usize {
    let marker = 0u8;
    std::ptr::from_ref(&marker).addr()
}

/// What evaluation gives back inside the evaluator, where a `RETURN` on its
/// way out travels the same road as an error.
type EvalResult = Result<Value, Unwind>;

/// A local binding: an atom and its value, if it has one yet.
type Binding = (AtomId, Option<Value>);

#[derive(Clone, Copy)]
enum BuiltinFn {
    /// Called with its arguments already evaluated.
    Subr(fn(&mut Interp, &[Value]) -> EvalResult),
    /// Called with its arguments as written.
    Fsubr(fn(&mut Interp, &List) -> EvalResult),
}

/// The evaluator and everything it knows: atoms and their values, types,
/// and built-in subroutines.
pub struct Interp {
    atoms: AtomTable,
    /// Every type, and the storage shape it's built on.
    types: HashMap<AtomId, Prim>,
    builtins: Vec<(&'static str, BuiltinFn)>,
    /// Local bindings, innermost last. A binding can exist without having
    /// a value yet.
    locals: Vec<Binding>,
    /// How many activations have been handed out.
    frames: u64,
    /// The source span of whatever is being evaluated right now.
    span: Option<Span>,
    /// The built-in running right now, for its error messages.
    calling: &'static str,
    /// How many bytes of stack evaluation is allowed to use.
    stack_budget: usize,
    /// Where the stack was when the outermost evaluation started.
    stack_base: Option<usize>,
    /// Values that `PUTPROP` has associated with a pair of objects: the
    /// item, the indicator, and the value.
    associations: Vec<(Value, Value, Value)>,
    /// Set while converting syntax that didn't come from a source file, so
    /// nothing made from it claims a place in one.
    detached: bool,
    /// Where source files come from.
    files: Box<dyn FileAccess>,
    /// The text of every file loaded so far.
    sources: SourceMap,
    /// Where `PRINC` and its relatives write.
    output: Box<dyn std::io::Write>,
    /// What went wrong in the files loaded so far.
    errors: Vec<MdlError>,
    /// What the program has defined so far.
    context: Context,
}

impl Interp {
    /// An evaluator with no source files to load. Fine for evaluating
    /// syntax that's handed to it directly.
    pub fn new() -> Self {
        Self::with_files(MemoryFiles::new())
    }

    /// An evaluator that gets its source files from `files`.
    pub fn with_files(files: impl FileAccess + 'static) -> Self {
        let mut interp = Self {
            atoms: AtomTable::new(),
            types: HashMap::new(),
            builtins: Vec::new(),
            locals: Vec::new(),
            frames: 0,
            span: None,
            calling: "",
            stack_budget: DEFAULT_STACK_BUDGET,
            stack_base: None,
            associations: Vec::new(),
            detached: false,
            files: Box::new(files),
            sources: SourceMap::new(),
            output: Box::new(std::io::stdout()),
            errors: Vec::new(),
            context: Context::new(),
        };

        for (ty, prim) in [
            (known::FIX, Prim::Fix),
            (known::ATOM, Prim::Atom),
            (known::CHARACTER, Prim::Char),
            (known::STRING, Prim::String),
            (known::LIST, Prim::List),
            (known::FORM, Prim::List),
            (known::FALSE, Prim::List),
            (known::SEGMENT, Prim::List),
            (known::DECL, Prim::List),
            (known::SPLICE, Prim::List),
            (known::FUNCTION, Prim::List),
            (known::MACRO, Prim::List),
            (known::ACTIVATION, Prim::Frame),
            (known::TABLE, Prim::Table),
            (known::BYTE, Prim::Fix),
            (known::CONSTANT, Prim::List),
            (known::GLOBAL, Prim::List),
            (known::VECTOR, Prim::Vector),
            (known::SUBR, Prim::Builtin),
            (known::FSUBR, Prim::Builtin),
        ] {
            interp.types.insert(ty, prim);
        }

        for &(name, func) in builtins::BUILTINS {
            let id = BuiltinId(u32::try_from(interp.builtins.len()).unwrap_or(u32::MAX));
            let ty = match func {
                BuiltinFn::Subr(_) => known::SUBR,
                BuiltinFn::Fsubr(_) => known::FSUBR,
            };
            interp.builtins.push((name, func));
            let atom = interp.atoms.intern(name);
            interp.atoms.set_global(atom, Value::builtin(id, ty));
        }

        // Infocom's source checks for this to tell its own compiler from
        // the MDL interpreter it was sometimes loaded into. ZILF sets it
        // too.
        interp.atoms.set_global(known::ZILCH, Value::truth());

        interp
    }

    /// What the program has defined so far.
    pub fn context(&self) -> &Context {
        &self.context
    }

    /// Gives up the evaluator and keeps what the program defined.
    pub fn into_context(self) -> Context {
        self.context
    }

    pub fn atoms(&self) -> &AtomTable {
        &self.atoms
    }

    /// Returns the atom with this name, creating it if it's new.
    pub fn intern(&mut self, name: &str) -> AtomId {
        self.atoms.intern(name)
    }

    /// The global value of an atom, if it has one.
    pub fn global(&self, atom: AtomId) -> Option<Value> {
        self.atoms.global(atom).cloned()
    }

    pub fn set_global(&mut self, atom: AtomId, value: Value) {
        self.atoms.set_global(atom, value);
    }

    /// The local value of an atom, if it has one.
    pub fn local(&self, atom: AtomId) -> Option<Value> {
        self.locals
            .iter()
            .rev()
            .find(|(bound, _)| *bound == atom)
            .and_then(|(_, value)| value.clone())
    }

    /// Changes the innermost local binding of an atom, or makes one if it
    /// has none.
    pub fn set_local(&mut self, atom: AtomId, value: Value) {
        match self
            .locals
            .iter_mut()
            .rev()
            .find(|(bound, _)| *bound == atom)
        {
            Some(binding) => binding.1 = Some(value),
            None => self.locals.push((atom, Some(value))),
        }
    }

    /// Adds a new local binding that hides any other for the same atom. The
    /// caller is responsible for taking it off again.
    fn bind(&mut self, atom: AtomId, value: Option<Value>) {
        self.locals.push((atom, value));
    }

    /// A fresh activation, unlike any handed out before.
    fn new_frame(&mut self) -> FrameId {
        self.frames += 1;
        FrameId(self.frames)
    }

    /// Sets how many bytes of stack evaluation may use before it gives up
    /// with an error. That limit is what turns runaway recursion in MDL
    /// code into an error message and not a crash.
    ///
    /// The default is 1 MiB, which suits a thread with the usual 2 MiB
    /// stack. MDL code that recurses deeply needs more than that: run the
    /// evaluator on a thread with a big stack and raise the budget to match,
    /// leaving some room to spare.
    pub fn set_stack_budget(&mut self, bytes: usize) {
        self.stack_budget = bytes;
    }

    /// Something that prints a value the way MDL would.
    pub fn display<'a>(&'a self, value: &'a Value) -> impl fmt::Display + 'a {
        Printed {
            interp: self,
            value,
            plain: false,
        }
    }

    /// Something that prints a value the way `PRINC` does, for a person to
    /// read: strings without their quotes, characters without `!\`, and
    /// atoms without backslashes.
    pub fn display_plain<'a>(&'a self, value: &'a Value) -> impl fmt::Display + 'a {
        Printed {
            interp: self,
            value,
            plain: true,
        }
    }

    /// Converts one object of syntax to a value and evaluates it.
    ///
    /// Returns `None` for syntax that doesn't stand for a value: a comment,
    /// or a `%%` form, which is evaluated and then thrown away. A `%` form
    /// that stands for several values has each of them evaluated, and the
    /// result is the last.
    pub fn eval_node(&mut self, node: &Node) -> Result<Option<Value>, MdlError> {
        let mut last = None;
        for value in self.convert(node)? {
            let result = self
                .eval_at(&value, Some(node.span))
                .map_err(Unwind::into_error)?;
            last = Some(result);
        }
        Ok(last)
    }

    /// Evaluates a value.
    pub fn eval(&mut self, value: &Value) -> Result<Value, MdlError> {
        self.eval_inner(value).map_err(Unwind::into_error)
    }

    fn eval_inner(&mut self, value: &Value) -> EvalResult {
        let here = stack_position();
        let Some(base) = self.stack_base else {
            // This is the outermost evaluation, so measure from here.
            self.stack_base = Some(here);
            let result = self.eval_value(value);
            self.stack_base = None;
            return result;
        };
        if base.abs_diff(here) > self.stack_budget {
            return Err(self.error(ErrorKind::TooDeep).into());
        }
        self.eval_value(value)
    }

    /// Evaluates a value that came from a known place in the source, so any
    /// error can point there.
    fn eval_at(&mut self, value: &Value, span: Option<Span>) -> EvalResult {
        let saved = self.span;
        if span.is_some() {
            self.span = span;
        }
        let result = self.eval_inner(value);
        self.span = saved;
        result
    }

    fn eval_value(&mut self, value: &Value) -> EvalResult {
        let ty = value.ty();
        match value.data() {
            Data::List(list) if ty == known::FORM => self.eval_form(list),
            Data::List(list) if ty == known::LIST => {
                let items = self.eval_items(list.cells())?;
                Ok(Value::list(List::from_values(items)))
            }
            Data::List(_) if ty == known::SEGMENT => {
                Err(self.error(ErrorKind::StraySegment).into())
            }
            Data::Vector(vector) if ty == known::VECTOR => {
                let cells = vector.to_vec().into_iter().map(|item| (item, None));
                let items = self.eval_items(cells)?;
                Ok(Value::vector(items))
            }
            // Everything else evaluates to itself.
            _ => Ok(value.clone()),
        }
    }

    /// Evaluates the elements of a structure, splicing in the results of any
    /// segments among them.
    fn eval_items(
        &mut self,
        cells: impl Iterator<Item = (Value, Option<Span>)>,
    ) -> Result<Vec<Value>, Unwind> {
        let mut items = Vec::new();
        for (item, span) in cells {
            if let Some(spliced) = self.eval_segment(&item, span)? {
                items.extend(spliced);
                continue;
            }
            let value = self.eval_at(&item, span)?;
            match value.as_splicing() {
                Some(spliced) => items.extend(spliced.iter()),
                None => items.push(value),
            }
        }
        Ok(items)
    }

    /// If this is a segment, evaluates it and returns the elements it
    /// stands for.
    fn eval_segment(
        &mut self,
        item: &Value,
        span: Option<Span>,
    ) -> Result<Option<Vec<Value>>, Unwind> {
        let Data::List(inner) = item.data() else {
            return Ok(None);
        };
        if item.ty() != known::SEGMENT {
            return Ok(None);
        }

        let result = self.eval_at(&Value::form(inner.clone()), span)?;
        match result.data() {
            Data::List(list) => Ok(Some(list.iter().collect())),
            Data::Vector(vector) => Ok(Some(vector.to_vec())),
            _ => {
                let ty = self.type_name(&result);
                Err(self
                    .error_at(ErrorKind::SegmentNotStructured { ty }, span)
                    .into())
            }
        }
    }

    fn eval_form(&mut self, form: &List) -> EvalResult {
        // An empty form is how false is written.
        let Some(head) = form.first() else {
            return Ok(Value::falsy());
        };

        let name = head.as_atom();
        let applicable = match name {
            Some(atom) => match self.global(atom).or_else(|| self.local(atom)) {
                Some(value) => value,
                None => {
                    let name = self.atoms.name(atom).to_owned();
                    return Err(self.error(ErrorKind::UnassignedCall { name }).into());
                }
            },
            None => self.eval_inner(&head)?,
        };

        self.apply(&applicable, Args::unevaluated(form.rest()), name)
    }

    /// Applies something to arguments. `name` is the atom it was called
    /// through, if there was one, for error messages.
    fn apply(&mut self, applicable: &Value, args: Args, name: Option<AtomId>) -> EvalResult {
        match applicable.data() {
            Data::Builtin(id) => match self.builtins.get(id.0 as usize).copied() {
                Some((name, BuiltinFn::Subr(subr))) => {
                    let evaluated = args.into_values(self)?;
                    self.call(name, |interp| subr(interp, &evaluated))
                }
                Some((name, BuiltinFn::Fsubr(fsubr))) => {
                    let written = args.into_written();
                    self.call(name, |interp| fsubr(interp, &written))
                }
                None => Err(self.not_applicable(applicable)),
            },
            Data::List(function) if applicable.ty() == known::FUNCTION => {
                self.apply_function(function, args, name)
            }
            Data::List(parts) if applicable.ty() == known::MACRO => {
                self.apply_macro(parts, args, name)
            }
            // A number picks an element out of a structure, or with a
            // second argument replaces it.
            Data::Fix(position) if applicable.ty() == known::FIX => {
                let mut values = args.into_values(self)?;
                let position = Value::fix(*position);
                match values.len() {
                    1 => {
                        values.push(position);
                        self.call("NTH", |interp| structure::nth(interp, &values))
                    }
                    2 => {
                        values.insert(1, position);
                        self.call("PUT", |interp| structure::put(interp, &values))
                    }
                    found => Err(self
                        .error(ErrorKind::WrongArgCount {
                            builtin: "a FIX",
                            expected: "a structure, or a structure and a new element",
                            found,
                        })
                        .into()),
                }
            }
            _ => Err(self.not_applicable(applicable)),
        }
    }

    fn not_applicable(&self, value: &Value) -> Unwind {
        let ty = self.type_name(value);
        self.error(ErrorKind::NotApplicable { ty }).into()
    }

    /// Runs a built-in with its name on record for error messages.
    fn call(
        &mut self,
        name: &'static str,
        run: impl FnOnce(&mut Interp) -> EvalResult,
    ) -> EvalResult {
        let saved = std::mem::replace(&mut self.calling, name);
        let result = run(self);
        self.calling = saved;
        result
    }

    /// Converts syntax to values, without evaluating it. The exception is a
    /// `%` form, which is evaluated on the spot and replaced by its result.
    ///
    /// Nearly everything converts to exactly one value. Comments and `%%`
    /// forms leave nothing behind, and a `%` form whose result is a `SPLICE`
    /// leaves each of the splice's elements.
    pub fn convert(&mut self, node: &Node) -> Result<Vec<Value>, MdlError> {
        match &node.kind {
            NodeKind::ReadMacro { discard, form } => self.read_macro(*discard, form),
            _ => Ok(self.convert_one(node)?.into_iter().collect()),
        }
    }

    /// Evaluates the form of a `%` or `%%` and returns what it leaves
    /// behind.
    fn read_macro(&mut self, discard: bool, form: &Node) -> Result<Vec<Value>, MdlError> {
        let Some(value) = self.convert_one(form)? else {
            return Ok(Vec::new());
        };
        let result = self
            .eval_at(&value, self.source_span(form.span))
            .map_err(Unwind::into_error)?;
        if discard {
            return Ok(Vec::new());
        }
        match result.data() {
            Data::List(elements) if result.ty() == known::SPLICE => Ok(elements.iter().collect()),
            _ => Ok(vec![result]),
        }
    }

    /// Converts syntax that has room for one value at most, which is
    /// everything but an element of a structure or something at top level.
    fn convert_one(&mut self, node: &Node) -> Result<Option<Value>, MdlError> {
        let span = self.source_span(node.span);
        let value = match &node.kind {
            NodeKind::Atom(name) => Value::atom(self.atoms.intern(name)),
            NodeKind::Number(number) => match i32::try_from(*number) {
                Ok(value) => Value::fix(value),
                Err(_) => {
                    let kind = ErrorKind::FixOutOfRange { value: *number };
                    return Err(self.error_at(kind, span));
                }
            },
            NodeKind::String(text) => Value::string(text),
            NodeKind::Char(ch) => Value::character(*ch),
            NodeKind::Form(items) => Value::form(self.convert_items(items)?),
            NodeKind::List(items) => Value::list(self.convert_items(items)?),
            // A uniform vector is treated as an ordinary vector, as ZILF
            // does.
            NodeKind::Vector(items) | NodeKind::UVector(items) => {
                Value::vector(self.convert_items(items)?.iter().collect())
            }
            NodeKind::Lval(inner) => return self.convert_prefixed(known::LVAL, inner, node.span),
            NodeKind::Gval(inner) => return self.convert_prefixed(known::GVAL, inner, node.span),
            NodeKind::Quote(inner) => return self.convert_prefixed(known::QUOTE, inner, node.span),
            NodeKind::Segment(inner) => match self.convert_one(inner)? {
                Some(form) => form.with_type(known::SEGMENT),
                None => return Ok(None),
            },
            NodeKind::Typed { ty, ty_span, value } => {
                let Some(value) = self.convert_one(value)? else {
                    return Ok(None);
                };
                let ty = self.atoms.intern(ty);
                let Some(&prim) = self.types.get(&ty) else {
                    let name = self.atoms.name(ty).to_owned();
                    let kind = ErrorKind::UnknownType { name };
                    return Err(self.error_at(kind, self.source_span(*ty_span)));
                };
                if prim != value.prim() {
                    let kind = ErrorKind::TypeMismatch {
                        ty: self.atoms.name(ty).to_owned(),
                        found: self.type_name(&value),
                    };
                    return Err(self.error_at(kind, span));
                }
                value.with_type(ty)
            }
            NodeKind::ReadMacro { discard, form } => {
                let mut values = self.read_macro(*discard, form)?;
                if values.len() > 1 {
                    return Err(self.error_at(ErrorKind::StraySplice, span));
                }
                return Ok(values.pop());
            }
            NodeKind::Comment(_) => return Ok(None),
        };
        Ok(Some(value))
    }

    fn convert_items(&mut self, nodes: &[Node]) -> Result<List, MdlError> {
        let mut cells = Vec::with_capacity(nodes.len());
        for node in nodes {
            let span = self.source_span(node.span);
            for value in self.convert(node)? {
                cells.push((value, span));
            }
        }
        Ok(List::from_cells(cells))
    }

    /// Converts `.X`, `,X`, or `'X` to the form it's shorthand for.
    fn convert_prefixed(
        &mut self,
        head: AtomId,
        inner: &Node,
        span: Span,
    ) -> Result<Option<Value>, MdlError> {
        let Some(value) = self.convert_one(inner)? else {
            return Ok(None);
        };
        Ok(Some(Value::form(List::from_cells(vec![
            (Value::atom(head), self.source_span(span)),
            (value, self.source_span(inner.span)),
        ]))))
    }

    /// The place in the source that some syntax came from, unless it
    /// didn't come from a source file at all.
    fn source_span(&self, span: Span) -> Option<Span> {
        (!self.detached).then_some(span)
    }

    fn type_name(&self, value: &Value) -> String {
        self.atoms.name(value.ty()).to_owned()
    }

    /// An error at whatever is being evaluated right now.
    fn error(&self, kind: ErrorKind) -> MdlError {
        MdlError {
            kind,
            span: self.span,
        }
    }

    /// An error at a particular place, falling back to whatever is being
    /// evaluated if the place isn't known.
    fn error_at(&self, kind: ErrorKind, span: Option<Span>) -> MdlError {
        MdlError {
            kind,
            span: span.or(self.span),
        }
    }

    // Helpers for built-ins checking their arguments.

    fn expect_count(
        &self,
        args: &[Value],
        count: usize,
        expected: &'static str,
    ) -> Result<(), MdlError> {
        if args.len() == count {
            Ok(())
        } else {
            Err(self.error(ErrorKind::WrongArgCount {
                builtin: self.calling,
                expected,
                found: args.len(),
            }))
        }
    }

    fn wrong_type(&self, args: &[Value], index: usize, expected: &'static str) -> MdlError {
        let found = args
            .get(index)
            .map_or_else(|| "nothing".to_owned(), |value| self.type_name(value));
        self.error(ErrorKind::WrongType {
            builtin: self.calling,
            index: index + 1,
            expected,
            found,
        })
    }

    fn fix_arg(&self, args: &[Value], index: usize) -> Result<i32, MdlError> {
        args.get(index)
            .and_then(Value::as_fix)
            .ok_or_else(|| self.wrong_type(args, index, "a FIX"))
    }

    fn fix_args(&self, args: &[Value]) -> Result<Vec<i32>, MdlError> {
        (0..args.len())
            .map(|index| self.fix_arg(args, index))
            .collect()
    }

    /// An error for a built-in given the wrong number of arguments.
    fn wrong_count(&self, expected: &'static str, found: usize) -> MdlError {
        self.error(ErrorKind::WrongArgCount {
            builtin: self.calling,
            expected,
            found,
        })
    }

    fn atom_arg(&self, args: &[Value], index: usize) -> Result<AtomId, MdlError> {
        args.get(index)
            .and_then(Value::as_atom)
            .ok_or_else(|| self.wrong_type(args, index, "an ATOM"))
    }
}

impl Default for Interp {
    fn default() -> Self {
        Self::new()
    }
}

/// Prints a value in a form that reads back as the same value.
struct Printed<'a> {
    interp: &'a Interp,
    value: &'a Value,
    /// Whether to leave out what's only there so the text reads back.
    plain: bool,
}

impl Printed<'_> {
    fn write(&self, f: &mut fmt::Formatter<'_>, value: &Value) -> fmt::Result {
        let ty = value.ty();
        match value.data() {
            Data::Table(id) => self.write_table(f, *id),
            Data::List(list) if ty == known::FORM => self.write_form(f, list),
            Data::List(list) if ty == known::SEGMENT => {
                f.write_str("!")?;
                self.write_form(f, list)
            }
            Data::List(list) if ty == known::LIST => self.write_items(f, "(", list.iter(), ")"),
            Data::Vector(vector) if ty == known::VECTOR => {
                self.write_items(f, "[", vector.to_vec().into_iter(), "]")
            }
            Data::Fix(number) if ty == known::FIX => write!(f, "{number}"),
            Data::Atom(atom) if ty == known::ATOM => self.write_atom(f, *atom),
            Data::Char(ch) if ty == known::CHARACTER => self.write_char(f, *ch),
            Data::String(text) if ty == known::STRING => self.write_string(f, &text.text()),

            // Anything else is written as its type followed by its data.
            data => {
                f.write_str("#")?;
                write_atom(f, self.interp.atoms.name(ty))?;
                f.write_str(" ")?;
                match data {
                    Data::Fix(number) => write!(f, "{number}"),
                    Data::Atom(atom) => self.write_atom(f, *atom),
                    Data::Char(ch) => self.write_char(f, *ch),
                    Data::String(text) => self.write_string(f, &text.text()),
                    Data::List(list) => self.write_items(f, "(", list.iter(), ")"),
                    Data::Vector(vector) => {
                        self.write_items(f, "[", vector.to_vec().into_iter(), "]")
                    }
                    Data::Frame(frame) => write!(f, "{}", frame.0),
                    Data::Table(id) => self.write_table(f, *id),
                    Data::Builtin(id) => {
                        let name = self
                            .interp
                            .builtins
                            .get(id.0 as usize)
                            .map_or("?", |(name, _)| name);
                        write_string(f, name)
                    }
                }
            }
        }
    }

    /// Writes a table as the form that would build it, the way ZILF does.
    fn write_table(&self, f: &mut fmt::Formatter<'_>, id: TableId) -> fmt::Result {
        let Some(table) = self.interp.context.table(id) else {
            return f.write_str("%<TABLE ()>");
        };

        let mut flags = Vec::new();
        if table.flags.byte {
            flags.push("BYTE");
        }
        match table.repeat {
            Some(count) => {
                f.write_str("%<ITABLE ")?;
                match table.length_prefix {
                    Some(Width::Byte) => f.write_str("BYTE ")?,
                    Some(Width::Word) => f.write_str("WORD ")?,
                    None => {}
                }
                write!(f, "{count} ")?;
            }
            None => {
                f.write_str("%<TABLE ")?;
                if table.length_prefix.is_some() {
                    flags.push("LENGTH");
                }
            }
        }
        if table.flags.pure {
            flags.push("PURE");
        }
        if table.flags.lexv {
            flags.push("LEXV");
        }
        if table.flags.string {
            flags.push("STRING");
        }
        write!(f, "({})", flags.join(" "))?;

        for element in &table.elements {
            f.write_str(" ")?;
            self.write(f, element)?;
        }
        f.write_str(">")
    }

    fn write_atom(&self, f: &mut fmt::Formatter<'_>, atom: AtomId) -> fmt::Result {
        let name = self.interp.atoms.name(atom);
        if self.plain {
            f.write_str(name)
        } else {
            write_atom(f, name)
        }
    }

    fn write_char(&self, f: &mut fmt::Formatter<'_>, ch: char) -> fmt::Result {
        if self.plain {
            write!(f, "{ch}")
        } else {
            write!(f, "!\\{ch}")
        }
    }

    fn write_string(&self, f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
        if self.plain {
            f.write_str(text)
        } else {
            write_string(f, text)
        }
    }

    /// Writes a form, using the `.X`, `,X`, and `'X` shorthands where they
    /// apply.
    fn write_form(&self, f: &mut fmt::Formatter<'_>, form: &List) -> fmt::Result {
        let mut items = form.iter();
        if let (Some(head), Some(operand), None) = (items.next(), items.next(), items.next()) {
            let prefix = match head.as_atom() {
                Some(known::LVAL) => Some("."),
                Some(known::GVAL) => Some(","),
                Some(known::QUOTE) => Some("'"),
                _ => None,
            };
            if let Some(prefix) = prefix {
                f.write_str(prefix)?;
                return self.write(f, &operand);
            }
        }
        self.write_items(f, "<", form.iter(), ">")
    }

    fn write_items(
        &self,
        f: &mut fmt::Formatter<'_>,
        open: &str,
        items: impl Iterator<Item = Value>,
        close: &str,
    ) -> fmt::Result {
        f.write_str(open)?;
        for (index, item) in items.enumerate() {
            if index > 0 {
                f.write_str(" ")?;
            }
            self.write(f, &item)?;
        }
        f.write_str(close)
    }
}

impl fmt::Display for Printed<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write(f, self.value)
    }
}

/// Helpers shared by the evaluator's tests.
#[cfg(test)]
mod testing {
    use super::{ErrorKind, Interp, MdlError};
    use crate::reader::Reader;
    use crate::source::FileId;

    pub(super) const FILE: FileId = FileId::new(0);

    /// Evaluates every top-level object in `text`, in one interpreter, and
    /// returns the printed form of the last value.
    pub(super) fn run(text: &str) -> Result<String, MdlError> {
        let mut interp = Interp::new();
        let mut last = String::new();
        for node in Reader::new(FILE, text) {
            let node = node.expect("expected the test source to read cleanly");
            if let Some(value) = interp.eval_node(&node)? {
                last = interp.display(&value).to_string();
            }
        }
        Ok(last)
    }

    pub(super) fn eval(text: &str) -> String {
        match run(text) {
            Ok(printed) => printed,
            Err(error) => panic!("{text} failed: {error}"),
        }
    }

    pub(super) fn fail(text: &str) -> ErrorKind {
        match run(text) {
            Ok(printed) => panic!("{text} should have failed but gave {printed}"),
            Err(error) => error.kind,
        }
    }

    pub(super) fn fail_span(text: &str) -> (u32, u32) {
        let span = run(text)
            .expect_err("expected an error")
            .span
            .expect("expected the error to have a span");
        (span.start, span.end)
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{FILE, eval, fail, fail_span, run};
    use super::*;
    use crate::reader::Reader;

    #[test]
    fn simple_values_evaluate_to_themselves() {
        assert_eq!(eval("42"), "42");
        assert_eq!(eval("\"West of House\""), "\"West of House\"");
        assert_eq!(eval("!\\A"), "!\\A");
        assert_eq!(eval("LANTERN"), "LANTERN");
    }

    #[test]
    fn an_empty_form_is_false() {
        assert_eq!(eval("<>"), "#FALSE ()");
    }

    #[test]
    fn addition_and_multiplication_take_any_number_of_arguments() {
        assert_eq!(eval("<+ 1 2>"), "3");
        assert_eq!(eval("<+ 1 2 3 4>"), "10");
        assert_eq!(eval("<+>"), "0");
        assert_eq!(eval("<* 2 3 4>"), "24");
        assert_eq!(eval("<*>"), "1");
    }

    #[test]
    fn subtraction_and_division_work_from_the_first_argument() {
        assert_eq!(eval("<- 10 1 2>"), "7");
        assert_eq!(eval("</ 100 5 2>"), "10");
    }

    #[test]
    fn with_one_argument_subtraction_negates_and_division_inverts() {
        assert_eq!(eval("<- 5>"), "-5");
        assert_eq!(eval("</ 5>"), "0");
        assert_eq!(eval("</ 1>"), "1");
        assert_eq!(eval("<->"), "0");
        assert_eq!(eval("</>"), "1");
    }

    #[test]
    fn division_truncates_toward_zero() {
        assert_eq!(eval("</ 7 2>"), "3");
        assert_eq!(eval("</ -7 2>"), "-3");
    }

    #[test]
    fn the_remainder_takes_the_sign_of_the_number_divided() {
        assert_eq!(eval("<MOD 7 2>"), "1");
        assert_eq!(eval("<MOD -7 2>"), "-1");
        assert_eq!(eval("<MOD 7 -2>"), "1");
    }

    #[test]
    fn dividing_by_zero_is_an_error() {
        assert_eq!(fail("</ 5 0>"), ErrorKind::DivisionByZero);
        assert_eq!(fail("</ 0>"), ErrorKind::DivisionByZero);
        assert_eq!(fail("<MOD 7 0>"), ErrorKind::DivisionByZero);
    }

    /// Numbers are 32 bits and wrap around, the way ZILF's do. MDL itself
    /// ran on a 36-bit machine.
    #[test]
    fn arithmetic_wraps_at_32_bits() {
        assert_eq!(eval("<+ 2147483647 1>"), "-2147483648");
        assert_eq!(eval("<- -2147483648>"), "-2147483648");
        assert_eq!(eval("<* 65536 65536>"), "0");
    }

    /// ZILF crashes outright on this one. Wrapping is consistent with the
    /// rest of the arithmetic.
    #[test]
    fn the_one_division_that_overflows_wraps_too() {
        assert_eq!(eval("</ -2147483648 -1>"), "-2147483648");
        assert_eq!(eval("<MOD -2147483648 -1>"), "0");
    }

    #[test]
    fn a_number_too_big_for_32_bits_is_an_error() {
        assert_eq!(
            fail("99999999999"),
            ErrorKind::FixOutOfRange {
                value: 99_999_999_999
            }
        );
    }

    #[test]
    fn min_and_max_pick_from_their_arguments() {
        assert_eq!(eval("<MAX 1 5 3>"), "5");
        assert_eq!(eval("<MIN 4 2>"), "2");
    }

    #[test]
    fn min_and_max_of_nothing_are_the_extremes() {
        assert_eq!(eval("<MIN>"), "2147483647");
        assert_eq!(eval("<MAX>"), "-2147483648");
    }

    /// ZILF doesn't have `ABS`. MDL does, so it's here.
    #[test]
    fn abs_drops_the_sign() {
        assert_eq!(eval("<ABS -4>"), "4");
        assert_eq!(eval("<ABS 4>"), "4");
    }

    #[test]
    fn arithmetic_insists_on_numbers() {
        assert_eq!(
            fail("<+ 1 \"a\">"),
            ErrorKind::WrongType {
                builtin: "+",
                index: 2,
                expected: "a FIX",
                found: "STRING".into()
            }
        );
    }

    #[test]
    fn number_comparisons_take_exactly_two_numbers() {
        assert_eq!(eval("<L? 1 2>"), "T");
        assert_eq!(eval("<L? 2 2>"), "#FALSE ()");
        assert_eq!(eval("<L=? 2 2>"), "T");
        assert_eq!(eval("<G? 3 2>"), "T");
        assert_eq!(eval("<G=? 2 2>"), "T");
        assert_eq!(eval("<G=? 1 2>"), "#FALSE ()");
        assert_eq!(
            fail("<L? 1 2 3>"),
            ErrorKind::WrongArgCount {
                builtin: "L?",
                expected: "exactly 2 arguments",
                found: 3
            }
        );
    }

    #[test]
    fn zero_and_one_have_their_own_tests() {
        assert_eq!(eval("<0? 0>"), "T");
        assert_eq!(eval("<0? 5>"), "#FALSE ()");
        assert_eq!(eval("<1? 1>"), "T");
        assert_eq!(eval("<1? 2>"), "#FALSE ()");
    }

    #[test]
    fn identity_is_by_value_for_simple_things() {
        assert_eq!(eval("<==? 1 1>"), "T");
        assert_eq!(eval("<==? FOO FOO>"), "T");
        assert_eq!(eval("<==? FOO BAR>"), "#FALSE ()");
        assert_eq!(eval("<==? !\\A !\\A>"), "T");
        assert_eq!(eval("<N==? 1 2>"), "T");
        assert_eq!(eval("<N==? 1 1>"), "#FALSE ()");
    }

    /// In MDL two separately made strings are different objects. ZILF says
    /// they're the same if their text matches, and that's what ZIL code
    /// written for ZILF will expect.
    #[test]
    fn strings_with_the_same_text_are_identical() {
        assert_eq!(eval("<==? \"A\" \"A\">"), "T");
        assert_eq!(eval("<==? \"A\" \"B\">"), "#FALSE ()");
    }

    #[test]
    fn two_lists_with_the_same_contents_are_equal_but_not_identical() {
        assert_eq!(eval("<==? '(1) '(1)>"), "#FALSE ()");
        assert_eq!(eval("<=? '(1) '(1)>"), "T");
        assert_eq!(eval("<=? '(1 (2 \"x\")) '(1 (2 \"x\"))>"), "T");
        assert_eq!(eval("<N=? 1 1>"), "#FALSE ()");
        assert_eq!(eval("<N=? '(1) '(2)>"), "T");
    }

    #[test]
    fn values_of_different_types_are_never_equal() {
        assert_eq!(eval("<=? 1 \"1\">"), "#FALSE ()");
        assert_eq!(eval("<=? '(1) '<1>>"), "#FALSE ()");
    }

    #[test]
    fn not_turns_false_into_true_and_everything_else_into_false() {
        assert_eq!(eval("<NOT <>>"), "T");
        assert_eq!(eval("<NOT 5>"), "#FALSE ()");
        assert_eq!(eval("<NOT 0>"), "#FALSE ()");
    }

    #[test]
    fn type_names_the_type_of_a_value() {
        assert_eq!(eval("<TYPE 5>"), "FIX");
        assert_eq!(eval("<TYPE \"x\">"), "STRING");
        assert_eq!(eval("<TYPE FOO>"), "ATOM");
        assert_eq!(eval("<TYPE !\\A>"), "CHARACTER");
        assert_eq!(eval("<TYPE <>>"), "FALSE");
        assert_eq!(eval("<TYPE '(1)>"), "LIST");
        assert_eq!(eval("<TYPE '<A>>"), "FORM");
        assert_eq!(eval("<TYPE '[1]>"), "VECTOR");
        assert_eq!(eval("<TYPE '!<A>>"), "SEGMENT");
        assert_eq!(eval("<TYPE ,+>"), "SUBR");
        assert_eq!(eval("<TYPE ,COND>"), "FSUBR");
    }

    #[test]
    fn quote_hands_back_its_argument_untouched() {
        assert_eq!(eval("<QUOTE <+ 1 2>>"), "<+ 1 2>");
        assert_eq!(eval("'<+ 1 2>"), "<+ 1 2>");
        assert_eq!(eval("'FOO"), "FOO");
        assert!(matches!(
            fail("<QUOTE>"),
            ErrorKind::WrongArgCount {
                builtin: "QUOTE",
                ..
            }
        ));
    }

    #[test]
    fn global_values_are_set_and_read_back() {
        assert_eq!(eval("<SETG SCORE 350>"), "350");
        assert_eq!(eval("<SETG SCORE 350> ,SCORE"), "350");
        assert_eq!(eval("<SETG SCORE 350> <GVAL SCORE>"), "350");
        assert_eq!(eval("<SETG A 1> <SETG A <+ ,A 1>> ,A"), "2");
    }

    #[test]
    fn local_values_are_set_and_read_back() {
        assert_eq!(eval("<SET X 6>"), "6");
        assert_eq!(eval("<SET X 6> .X"), "6");
        assert_eq!(eval("<SET X 6> <SET X 7> <LVAL X>"), "7");
    }

    #[test]
    fn global_and_local_values_of_one_atom_are_separate() {
        assert_eq!(eval("<SETG X 1> <SET X 2> (,X .X)"), "(1 2)");
    }

    #[test]
    fn reading_a_value_that_was_never_set_is_an_error() {
        assert_eq!(
            fail(",NOPE"),
            ErrorKind::UnassignedGlobal {
                name: "NOPE".into()
            }
        );
        assert_eq!(
            fail(".NOPE"),
            ErrorKind::UnassignedLocal {
                name: "NOPE".into()
            }
        );
    }

    #[test]
    fn assigned_tests_say_whether_a_value_was_set() {
        assert_eq!(eval("<GASSIGNED? X>"), "#FALSE ()");
        assert_eq!(eval("<SETG X 5> <GASSIGNED? X>"), "T");
        assert_eq!(eval("<ASSIGNED? X>"), "#FALSE ()");
        assert_eq!(eval("<SET X 5> <ASSIGNED? X>"), "T");
        assert_eq!(eval("<SETG X 5> <ASSIGNED? X>"), "#FALSE ()");
    }

    #[test]
    fn setting_something_that_is_not_an_atom_is_an_error() {
        assert!(matches!(
            fail("<SETG 5 5>"),
            ErrorKind::WrongType {
                builtin: "SETG",
                index: 1,
                ..
            }
        ));
    }

    #[test]
    fn cond_runs_the_first_clause_whose_test_is_true() {
        assert_eq!(eval("<COND (<> 1) (T 2) (T 3)>"), "2");
        assert_eq!(eval("<COND (<L? 1 2> <+ 1 1> <+ 2 2>)>"), "4");
    }

    #[test]
    fn a_cond_clause_with_only_a_test_gives_the_value_of_the_test() {
        assert_eq!(eval("<COND (5)>"), "5");
        assert_eq!(eval("<COND (<> 1) (T)>"), "T");
    }

    #[test]
    fn a_cond_with_no_true_clause_is_false() {
        assert_eq!(eval("<COND (<> 1)>"), "#FALSE ()");
    }

    #[test]
    fn cond_only_evaluates_what_it_needs() {
        assert_eq!(eval("<COND (T 1) (<NO-SUCH-THING> 2)>"), "1");
        assert_eq!(eval("<COND (<> <NO-SUCH-THING>) (T 2)>"), "2");
    }

    #[test]
    fn a_malformed_cond_is_an_error() {
        assert!(matches!(
            fail("<COND>"),
            ErrorKind::WrongArgCount {
                builtin: "COND",
                ..
            }
        ));
        assert_eq!(fail("<COND ()>"), ErrorKind::BadCondClause);
        assert_eq!(fail("<COND 5>"), ErrorKind::BadCondClause);
    }

    #[test]
    fn and_stops_at_the_first_false() {
        assert_eq!(eval("<AND>"), "T");
        assert_eq!(eval("<AND 1 2>"), "2");
        assert_eq!(eval("<AND 1 <> <NO-SUCH-THING>>"), "#FALSE ()");
    }

    #[test]
    fn or_stops_at_the_first_true() {
        assert_eq!(eval("<OR>"), "#FALSE ()");
        assert_eq!(eval("<OR <> 2 <NO-SUCH-THING>>"), "2");
        assert_eq!(eval("<OR <> #FALSE (1)>"), "#FALSE (1)");
    }

    #[test]
    fn evaluating_a_list_or_vector_evaluates_what_is_in_it() {
        assert_eq!(eval("(1 <+ 1 1> 3)"), "(1 2 3)");
        assert_eq!(eval("[<+ 1 1> (<* 2 2>)]"), "[2 (4)]");
        assert_eq!(eval("'(1 <+ 1 1> 3)"), "(1 <+ 1 1> 3)");
    }

    #[test]
    fn segments_are_spliced_into_the_structure_around_them() {
        assert_eq!(eval("(1 !'(2 3) 4)"), "(1 2 3 4)");
        assert_eq!(eval("[!'(2 3) !'[4]]"), "[2 3 4]");
        assert_eq!(eval("<SET L '(2 3)> (1 !.L)"), "(1 2 3)");
        assert_eq!(eval("<SETG L '(2 3)> (1 !,L)"), "(1 2 3)");
        assert_eq!(eval("(1 !'() 2)"), "(1 2)");
    }

    #[test]
    fn segments_are_spliced_into_arguments_too() {
        assert_eq!(eval("<+ 1 !'(2 3)>"), "6");
    }

    #[test]
    fn a_segment_has_to_produce_a_structure() {
        assert_eq!(
            fail("(1 !<+ 1 1>)"),
            ErrorKind::SegmentNotStructured { ty: "FIX".into() }
        );
    }

    #[test]
    fn calling_something_undefined_is_an_error() {
        assert_eq!(
            fail("<FROTZ 1>"),
            ErrorKind::UnassignedCall {
                name: "FROTZ".into()
            }
        );
    }

    #[test]
    fn calling_something_that_is_not_callable_is_an_error() {
        assert_eq!(
            fail("<SETG FROTZ \"lamp\"> <FROTZ 1>"),
            ErrorKind::NotApplicable {
                ty: "STRING".into()
            }
        );
    }

    #[test]
    fn the_thing_being_called_can_be_computed() {
        assert_eq!(eval("<,+ 1 2>"), "3");
        assert_eq!(eval("<<COND (T ,*)> 3 4>"), "12");
    }

    #[test]
    fn a_local_value_is_called_when_there_is_no_global_one() {
        assert_eq!(eval("<SET PLUS ,+> <PLUS 1 2>"), "3");
    }

    #[test]
    fn a_percent_form_is_replaced_by_its_value_as_it_is_read() {
        assert_eq!(eval("'(1 %<+ 1 1> 3)"), "(1 2 3)");
        assert_eq!(eval("<SETG N 5> '<FOO %,N>"), "<FOO 5>");
    }

    #[test]
    fn a_double_percent_form_is_evaluated_and_leaves_nothing_behind() {
        assert_eq!(eval("'(1 %%<SETG SEEN T> 3)"), "(1 3)");
        assert_eq!(eval("'(1 %%<SETG SEEN T> 3) ,SEEN"), "T");
        assert_eq!(eval("5 %%<+ 1 1>"), "5");
    }

    #[test]
    fn comments_leave_nothing_behind() {
        assert_eq!(eval("(1 ;2 3)"), "(1 3)");
        assert_eq!(eval("<+ 1 ;\"not this\" 2>"), "3");
        assert_eq!(eval("5 ;<NO-SUCH-THING>"), "5");
    }

    #[test]
    fn a_typed_object_takes_on_the_type_it_names() {
        assert_eq!(eval("#FALSE (1 2)"), "#FALSE (1 2)");
        assert_eq!(eval("<TYPE #FALSE ()>"), "FALSE");
        assert_eq!(eval("#FIX 5"), "5");
        assert_eq!(eval("<TYPE '#DECL ((X) FIX)>"), "DECL");
        assert_eq!(eval("'#DECL ((X) FIX)"), "#DECL ((X) FIX)");
    }

    #[test]
    fn a_typed_object_needs_a_real_type_and_the_right_kind_of_data() {
        assert_eq!(
            fail("#FROB 5"),
            ErrorKind::UnknownType {
                name: "FROB".into()
            }
        );
        assert_eq!(
            fail("#FALSE 5"),
            ErrorKind::TypeMismatch {
                ty: "FALSE".into(),
                found: "FIX".into()
            }
        );
    }

    /// ZILF reads `![...]` as a plain vector, so that's what this does.
    #[test]
    fn a_uniform_vector_is_an_ordinary_vector() {
        assert_eq!(eval("'![1 2]"), "[1 2]");
        assert_eq!(eval("<TYPE '![1 2]>"), "VECTOR");
    }

    #[test]
    fn forms_print_with_their_shorthand() {
        assert_eq!(eval("'<GVAL X>"), ",X");
        assert_eq!(eval("'<LVAL X>"), ".X");
        assert_eq!(eval("'<QUOTE X>"), "'X");
        assert_eq!(eval("''X"), "'X");
        assert_eq!(eval("'<GVAL X Y>"), "<GVAL X Y>");
        assert_eq!(eval("'<>"), "<>");
        assert_eq!(eval("'<A <B> (C)>"), "<A <B> (C)>");
    }

    #[test]
    fn segments_print_with_a_bang() {
        assert_eq!(eval("'(1 !<A> !.B !,C)"), "(1 !<A> !.B !,C)");
    }

    #[test]
    fn built_ins_print_as_their_type_and_name() {
        assert_eq!(eval(",+"), "#SUBR \"+\"");
        assert_eq!(eval(",COND"), "#FSUBR \"COND\"");
    }

    #[test]
    fn strings_and_atoms_print_with_the_escapes_they_need() {
        assert_eq!(eval(r#""a\"b\\c""#), r#""a\"b\\c""#);
        assert_eq!(eval("'\\,A\\ B"), "\\,A\\ B");
    }

    /// An atom whose name looks like a number prints with a backslash, so it
    /// reads back as an atom. That's what the MDL manual says `PRINT` does.
    /// ZILF leaves the backslash off, which prints something that reads back
    /// as a number.
    #[test]
    fn an_atom_that_looks_like_a_number_prints_with_a_backslash() {
        assert_eq!(eval("'\\1"), "\\1");
        assert_eq!(eval("<TYPE '\\1>"), "ATOM");
    }

    #[test]
    fn an_error_points_at_the_innermost_thing_that_went_wrong() {
        assert_eq!(fail_span("<+ 1 <FROTZ>>"), (5, 12));
        assert_eq!(fail_span("  <+ 1 \"a\">"), (2, 11));
        assert_eq!(fail_span("<COND (<> 1) 5>"), (13, 14));
        assert_eq!(fail_span("(1 2 ,NOPE)"), (5, 10));
    }

    #[test]
    fn an_error_in_a_percent_form_points_at_the_form() {
        assert_eq!(fail_span("'(1 %<FROTZ>)"), (5, 12));
    }

    #[test]
    fn an_unknown_type_points_at_the_type_name() {
        assert_eq!(fail_span("(1 #FROB 5)"), (4, 8));
    }

    #[test]
    fn errors_read_as_sentences() {
        let error = run("<+ 1 \"a\">").unwrap_err();
        assert_eq!(
            error.to_string(),
            "+: argument 2 should be a FIX, but it's of type STRING"
        );

        let error = run("<L? 1>").unwrap_err();
        assert_eq!(
            error.to_string(),
            "L? takes exactly 2 arguments, but was given 1"
        );
    }

    #[test]
    fn an_error_does_not_disturb_what_came_before() {
        let mut interp = Interp::new();
        let nodes: Vec<_> = Reader::new(FILE, "<SETG X 1> <SETG X <FROTZ>> ,X")
            .map(Result::unwrap)
            .collect();

        assert!(interp.eval_node(&nodes[0]).is_ok());
        assert!(interp.eval_node(&nodes[1]).is_err());
        let value = interp.eval_node(&nodes[2]).unwrap().unwrap();
        assert_eq!(interp.display(&value).to_string(), "1");
    }

    #[test]
    fn runaway_recursion_is_an_error_and_not_a_crash() {
        assert_eq!(
            fail("<DEFINE FOREVER (N) <+ 1 <FOREVER .N>>> <FOREVER 1>"),
            ErrorKind::TooDeep
        );
    }

    #[test]
    fn evaluation_works_again_after_going_too_deep() {
        let mut interp = Interp::new();
        let nodes: Vec<_> = Reader::new(FILE, "<DEFINE F () <F>> <F> <+ 1 2>")
            .map(Result::unwrap)
            .collect();

        assert!(interp.eval_node(&nodes[0]).is_ok());
        assert_eq!(
            interp.eval_node(&nodes[1]).unwrap_err().kind,
            ErrorKind::TooDeep
        );
        let value = interp.eval_node(&nodes[2]).unwrap().unwrap();
        assert_eq!(interp.display(&value).to_string(), "3");
    }

    #[test]
    fn deeply_nested_source_still_evaluates() {
        let depth = 200;
        let text = format!("{}1{}", "<+ 1 ".repeat(depth), ">".repeat(depth));

        assert_eq!(eval(&text), (depth + 1).to_string());
    }

    #[test]
    fn evaluation_that_goes_too_deep_is_an_error_and_not_a_crash() {
        let mut interp = Interp::new();
        interp.set_stack_budget(64 * 1024);
        let plus = interp.intern("+");
        let mut value = Value::fix(1);
        for _ in 0..2000 {
            value = Value::form(List::from_values([Value::atom(plus), value]));
        }

        assert_eq!(interp.eval(&value).unwrap_err().kind, ErrorKind::TooDeep);
    }
}
