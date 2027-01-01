//! Reads ZIL source text into syntax.
//!
//! The [`Lexer`] splits text into tokens and the [`Reader`] builds [`Node`]s
//! out of them, one top-level object at a time. That one-at-a-time shape is
//! deliberate: evaluating one form can change what the next one means, or
//! pull in a whole other file, so whoever drives the reader gets to act
//! between forms.
//!
//! The reader never evaluates anything. A `%<...>` is recorded as a
//! [`NodeKind::ReadMacro`] and left for the evaluator to expand when it picks
//! the form up. Strictly speaking, MDL evaluates those the instant they're
//! read. The difference only shows if a `%` form changes how the rest of the
//! very form it sits inside gets read, and in exchange the reader works
//! without an evaluator behind it.

mod error;
mod lexer;
mod node;

pub use error::ReadError;
pub use lexer::{
    Bracket, Lexer, Token, TokenKind, decode_atom, decode_char, decode_number, decode_string,
};
pub use node::{Node, NodeKind};
pub(crate) use node::{write_atom, write_string};

use crate::source::{FileId, Span};

/// How deeply objects can nest before the reader gives up. Real ZIL doesn't
/// come anywhere close; this is here so hostile input can't run the reader
/// out of stack.
const MAX_NESTING: usize = 256;

/// Reads top-level objects from source text, one per call.
///
/// When an object has an error in it, the reader reports the error and skips
/// to where that object would have ended, so the objects after it still get
/// read.
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    lexer: Lexer<'a>,
    /// How many brackets are open right now. Used to find the end of a broken
    /// object.
    open: usize,
    /// How deep the reader's own recursion is.
    nesting: usize,
}

impl<'a> Reader<'a> {
    pub fn new(file: FileId, text: &'a str) -> Self {
        Self {
            lexer: Lexer::new(file, text),
            open: 0,
            nesting: 0,
        }
    }

    /// Reads the next top-level object, or returns `None` at the end of the
    /// text.
    pub fn next_form(&mut self) -> Option<Result<Node, ReadError>> {
        self.open = 0;
        self.nesting = 0;

        let token = match self.lexer.next()? {
            Ok(token) => token,
            Err(error) => return Some(Err(error)),
        };

        let result = self.read(token);
        if result.is_err() {
            self.skip_to_end_of_object();
        }
        Some(result)
    }

    fn read(&mut self, token: Token) -> Result<Node, ReadError> {
        if self.nesting >= MAX_NESTING {
            return Err(ReadError::TooDeeplyNested { span: token.span });
        }
        self.nesting += 1;
        let result = self.read_object(token);
        self.nesting -= 1;
        result
    }

    fn read_object(&mut self, token: Token) -> Result<Node, ReadError> {
        let span = token.span;
        let text = self.lexer.slice(span);

        match token.kind {
            TokenKind::Atom => Ok(Node::new(NodeKind::Atom(decode_atom(text)), span)),
            TokenKind::Number => decode_number(text)
                .map(|value| Node::new(NodeKind::Number(value), span))
                .ok_or(ReadError::NumberOutOfRange { span }),
            TokenKind::String => Ok(Node::new(NodeKind::String(decode_string(text)), span)),
            TokenKind::Char => decode_char(text)
                .map(|ch| Node::new(NodeKind::Char(ch), span))
                .ok_or(ReadError::UnterminatedCharacter { span }),

            TokenKind::Open(Bracket::Brace) => {
                // Count it as open so recovery skips the whole template.
                self.open += 1;
                Err(ReadError::UnsupportedTemplate { span })
            }
            TokenKind::Open(bracket) => {
                let (items, close) = self.read_items(bracket, span)?;
                let kind = match bracket {
                    Bracket::Angle => NodeKind::Form(items),
                    Bracket::Paren => NodeKind::List(items),
                    Bracket::Square | Bracket::Brace => NodeKind::Vector(items),
                };
                Ok(Node::new(kind, span.to(close)))
            }
            TokenKind::UVectorOpen => {
                let (items, close) = self.read_items(Bracket::Square, span)?;
                Ok(Node::new(NodeKind::UVector(items), span.to(close)))
            }
            TokenKind::SegmentOpen => {
                let (items, close) = self.read_items(Bracket::Angle, span)?;
                let form = Node::new(NodeKind::Form(items), after_bang(span).to(close));
                Ok(Node::new(NodeKind::Segment(Box::new(form)), span.to(close)))
            }
            TokenKind::Close(found) => Err(ReadError::UnexpectedClose { found, span }),

            TokenKind::Dot => self.prefixed(span, ".", NodeKind::Lval),
            TokenKind::Comma => self.prefixed(span, ",", NodeKind::Gval),
            TokenKind::Quote => self.prefixed(span, "'", NodeKind::Quote),
            TokenKind::Semicolon => self.prefixed(span, ";", NodeKind::Comment),
            TokenKind::Percent => self.prefixed(span, "%", |form| NodeKind::ReadMacro {
                discard: false,
                form,
            }),
            TokenKind::PercentPercent => self.prefixed(span, "%%", |form| NodeKind::ReadMacro {
                discard: true,
                form,
            }),
            TokenKind::BangDot => self.segment_of(span, "!.", NodeKind::Lval),
            TokenKind::BangComma => self.segment_of(span, "!,", NodeKind::Gval),
            TokenKind::BangQuote => self.segment_of(span, "!'", NodeKind::Quote),

            TokenKind::Hash => self.typed(span),
        }
    }

    /// Reads objects up to the bracket that closes `bracket`, returning them
    /// along with the span of that closing bracket.
    fn read_items(
        &mut self,
        bracket: Bracket,
        opened: Span,
    ) -> Result<(Vec<Node>, Span), ReadError> {
        self.open += 1;
        let mut items = Vec::new();

        loop {
            let token = match self.lexer.next() {
                Some(token) => token?,
                None => {
                    return Err(ReadError::UnclosedDelimiter {
                        bracket,
                        span: opened,
                    });
                }
            };

            match token.kind {
                TokenKind::Close(found) => {
                    self.open = self.open.saturating_sub(1);
                    if found == bracket {
                        return Ok((items, token.span));
                    }
                    return Err(ReadError::MismatchedClose {
                        expected: bracket,
                        found,
                        span: token.span,
                        opened,
                    });
                }
                _ => items.push(self.read(token)?),
            }
        }
    }

    /// Reads the object a prefix applies to.
    fn operand(&mut self, prefix: &'static str, span: Span) -> Result<Node, ReadError> {
        match self.lexer.next() {
            None => Err(ReadError::MissingOperand { prefix, span }),
            Some(Err(error)) => Err(error),
            Some(Ok(token)) => {
                if matches!(token.kind, TokenKind::Close(_)) {
                    // The closer has been consumed, so it no longer counts
                    // as something recovery has to look for.
                    self.open = self.open.saturating_sub(1);
                    return Err(ReadError::MissingOperand { prefix, span });
                }
                self.read(token)
            }
        }
    }

    fn prefixed(
        &mut self,
        span: Span,
        prefix: &'static str,
        wrap: impl FnOnce(Box<Node>) -> NodeKind,
    ) -> Result<Node, ReadError> {
        let inner = self.operand(prefix, span)?;
        let whole = span.to(inner.span);
        Ok(Node::new(wrap(Box::new(inner)), whole))
    }

    /// Reads `!.X`, `!,X`, or `!'X`: a segment wrapping a local value, a
    /// global value, or something quoted.
    fn segment_of(
        &mut self,
        span: Span,
        prefix: &'static str,
        wrap: impl FnOnce(Box<Node>) -> NodeKind,
    ) -> Result<Node, ReadError> {
        let inner = self.operand(prefix, span)?;
        let whole = span.to(inner.span);
        let value = Node::new(wrap(Box::new(inner)), after_bang(span).to(whole));
        Ok(Node::new(NodeKind::Segment(Box::new(value)), whole))
    }

    fn typed(&mut self, span: Span) -> Result<Node, ReadError> {
        let name = match self.lexer.next() {
            Some(Ok(token)) if token.kind == TokenKind::Atom => token,
            Some(Ok(token)) => {
                if matches!(token.kind, TokenKind::Close(_)) {
                    self.open = self.open.saturating_sub(1);
                }
                return Err(ReadError::ExpectedTypeName { span });
            }
            Some(Err(error)) => return Err(error),
            None => return Err(ReadError::ExpectedTypeName { span }),
        };

        let ty = decode_atom(self.lexer.slice(name.span));
        let value = self.operand("#", span.to(name.span))?;
        let whole = span.to(value.span);
        Ok(Node::new(
            NodeKind::Typed {
                ty,
                ty_span: name.span,
                value: Box::new(value),
            },
            whole,
        ))
    }

    /// After an error, skips tokens until every bracket that was open at the
    /// time has been closed.
    fn skip_to_end_of_object(&mut self) {
        while self.open > 0 {
            match self.lexer.next() {
                None => break,
                Some(Err(_)) => {}
                Some(Ok(token)) => match token.kind {
                    TokenKind::Open(_) | TokenKind::SegmentOpen | TokenKind::UVectorOpen => {
                        self.open += 1;
                    }
                    TokenKind::Close(_) => self.open -= 1,
                    _ => {}
                },
            }
        }
    }
}

impl Iterator for Reader<'_> {
    type Item = Result<Node, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_form()
    }
}

/// The span of a two-character `!` token with the `!` left off.
fn after_bang(span: Span) -> Span {
    Span {
        start: span.start.saturating_add(1).min(span.end),
        ..span
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: FileId = FileId::new(0);

    fn read_all(text: &str) -> Vec<Result<Node, ReadError>> {
        Reader::new(FILE, text).collect()
    }

    fn read_ok(text: &str) -> Vec<Node> {
        read_all(text)
            .into_iter()
            .map(|result| result.expect("expected a clean read"))
            .collect()
    }

    fn read_one(text: &str) -> Node {
        let mut nodes = read_ok(text);
        assert_eq!(nodes.len(), 1, "expected exactly one object in {text:?}");
        nodes.remove(0)
    }

    fn read_error(text: &str) -> ReadError {
        read_all(text)
            .into_iter()
            .find_map(Result::err)
            .expect("expected a read error")
    }

    /// Reads text and writes it back out, one top-level object per line.
    fn round_trip(text: &str) -> String {
        read_ok(text)
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn span(start: usize, end: usize) -> Span {
        Span::new(FILE, start, end)
    }

    fn items(node: &Node) -> &[Node] {
        match &node.kind {
            NodeKind::Form(items)
            | NodeKind::List(items)
            | NodeKind::Vector(items)
            | NodeKind::UVector(items) => items,
            other => panic!("expected a structure, found {other:?}"),
        }
    }

    #[test]
    fn empty_text_has_nothing_to_read() {
        assert!(read_all("").is_empty());
        assert!(read_all(" \n\t\u{c}").is_empty());
    }

    #[test]
    fn atoms_numbers_strings_and_characters_read_as_themselves() {
        assert_eq!(read_one("ZORK").kind, NodeKind::Atom("ZORK".into()));
        assert_eq!(read_one("-12").kind, NodeKind::Number(-12));
        assert_eq!(read_one("*17*").kind, NodeKind::Number(15));
        assert_eq!(
            read_one("\"West of House\"").kind,
            NodeKind::String("West of House".into())
        );
        assert_eq!(read_one("!\\A").kind, NodeKind::Char('A'));
    }

    #[test]
    fn each_bracket_makes_its_own_kind_of_structure() {
        assert!(matches!(read_one("<A B>").kind, NodeKind::Form(_)));
        assert!(matches!(read_one("(A B)").kind, NodeKind::List(_)));
        assert!(matches!(read_one("[A B]").kind, NodeKind::Vector(_)));
        assert!(matches!(read_one("![A B!]").kind, NodeKind::UVector(_)));
    }

    #[test]
    fn an_empty_form_reads_as_a_form_with_nothing_in_it() {
        assert_eq!(read_one("<>").kind, NodeKind::Form(vec![]));
    }

    #[test]
    fn a_uniform_vector_can_close_with_or_without_the_bang() {
        assert_eq!(round_trip("![1 2 3]"), "![1 2 3!]");
        assert_eq!(round_trip("![1 2 3!]"), "![1 2 3!]");
    }

    #[test]
    fn a_bang_closer_works_on_any_structure() {
        assert_eq!(round_trip("<A (B!) [C!] !>"), "<A (B) [C]>");
    }

    #[test]
    fn structures_nest() {
        let node = read_one("<COND (<EQUAL? .X 1> <RTRUE>) (T <RFALSE>)>");
        let clauses = items(&node);

        assert_eq!(clauses.len(), 3);
        assert_eq!(clauses[0].kind, NodeKind::Atom("COND".into()));
        assert!(matches!(clauses[1].kind, NodeKind::List(_)));
        assert_eq!(items(&clauses[1]).len(), 2);
    }

    #[test]
    fn value_prefixes_stay_as_written() {
        let node = read_one("<SET X ,HERE>");
        let NodeKind::Gval(inner) = &items(&node)[2].kind else {
            panic!("expected a global value");
        };
        assert_eq!(inner.kind, NodeKind::Atom("HERE".into()));

        assert!(matches!(read_one(".X").kind, NodeKind::Lval(_)));
        assert!(matches!(read_one("'X").kind, NodeKind::Quote(_)));
    }

    #[test]
    fn prefixes_apply_to_any_object_not_only_atoms() {
        assert_eq!(
            round_trip(".<FOO> ,<BAR> '<BAZ 1> '(A B)"),
            ".<FOO>\n,<BAR>\n'<BAZ 1>\n'(A B)"
        );
    }

    #[test]
    fn prefixes_stack() {
        assert_eq!(round_trip("'.X"), "'.X");
        assert!(matches!(read_one("''X").kind, NodeKind::Quote(_)));
    }

    #[test]
    fn segments_wrap_a_form_or_a_value() {
        let NodeKind::Segment(inner) = read_one("!<MAPF ,LIST>").kind else {
            panic!("expected a segment");
        };
        assert!(matches!(inner.kind, NodeKind::Form(_)));

        let NodeKind::Segment(inner) = read_one("!.ARGS").kind else {
            panic!("expected a segment");
        };
        assert!(matches!(inner.kind, NodeKind::Lval(_)));

        let NodeKind::Segment(inner) = read_one("!,WORDS").kind else {
            panic!("expected a segment");
        };
        assert!(matches!(inner.kind, NodeKind::Gval(_)));

        let NodeKind::Segment(inner) = read_one("!'(A B)").kind else {
            panic!("expected a segment");
        };
        assert!(matches!(inner.kind, NodeKind::Quote(_)));
        assert_eq!(round_trip("(1 !'(A B) 2)"), "(1 !'(A B) 2)");
    }

    #[test]
    fn a_macro_body_with_segments_reads_cleanly() {
        let text = "<DEFMAC VERB? (\"ARGS\" ATMS) <MULTIFROB PRSA .ATMS>>";
        assert_eq!(round_trip(text), text);

        let text = "<FORM PROG () !.BODY !<MAPF ,LIST ,X>>";
        assert_eq!(round_trip(text), text);
    }

    #[test]
    fn a_typed_object_keeps_its_type_name_and_value() {
        let node = read_one("#DECL ((X) FIX)");
        let NodeKind::Typed { ty, ty_span, value } = node.kind else {
            panic!("expected a typed object");
        };

        assert_eq!(ty, "DECL");
        assert_eq!(ty_span, span(1, 5));
        assert!(matches!(value.kind, NodeKind::List(_)));
    }

    /// The reader records `%` forms and leaves evaluating them to whoever is
    /// driving it. MDL proper evaluates them on the spot, so this is a known
    /// and deliberate difference.
    #[test]
    fn read_macros_are_recorded_and_not_evaluated() {
        let node = read_one("%<COND (<==? ,ZORK-NUMBER 1> 10) (T 20)>");
        let NodeKind::ReadMacro { discard, form } = node.kind else {
            panic!("expected a read macro");
        };
        assert!(!discard);
        assert!(matches!(form.kind, NodeKind::Form(_)));

        let node = read_one("%%<SETG DEBUG T>");
        assert!(matches!(
            node.kind,
            NodeKind::ReadMacro { discard: true, .. }
        ));
    }

    #[test]
    fn a_semicolon_comments_out_exactly_one_object() {
        let nodes = read_ok(";\"a note\" <GO> ;<OLD CODE (HERE)> <STOP>");

        assert_eq!(nodes.len(), 4);
        assert!(nodes[0].is_comment());
        assert!(!nodes[1].is_comment());
        assert!(nodes[2].is_comment());
        assert_eq!(nodes[3].to_string(), "<STOP>");
    }

    #[test]
    fn comments_inside_a_structure_stay_in_the_tree() {
        let node = read_one("<TELL \"Hi\" ;\"greeting\" CR>");
        let parts = items(&node);

        assert_eq!(parts.len(), 4);
        assert!(parts[2].is_comment());
    }

    #[test]
    fn prefixes_separate_objects_without_needing_a_space() {
        assert_eq!(round_trip("<TELL D ,PRSO,PRSI>"), "<TELL D ,PRSO ,PRSI>");
        assert_eq!(round_trip("(A'B C;\"note\" D)"), "(A 'B C ;\"note\" D)");
        assert_eq!(round_trip("[X%<Y>]"), "[X %<Y>]");
        assert_eq!(round_trip("(X#FALSE ())"), "(X #FALSE ())");
    }

    #[test]
    fn a_space_between_a_prefix_and_its_object_is_allowed() {
        assert_eq!(round_trip("; \"spaced out\""), ";\"spaced out\"");
    }

    #[test]
    fn a_routine_reads_back_the_way_it_was_written() {
        let text = "<ROUTINE V-LOOK (\"OPTIONAL\" (RARG <>) \"AUX\" X) \
                    <COND (<DESCRIBE-ROOM T> <DESCRIBE-OBJECTS ,HERE>)> <RTRUE>>";

        assert_eq!(round_trip(text), text);
    }

    #[test]
    fn an_object_definition_reads_back_the_way_it_was_written() {
        let text = "<OBJECT LANTERN (IN LIVING-ROOM) (SYNONYM LAMP LANTERN LIGHT) \
                    (DESC \"brass lantern\") (FLAGS TAKEBIT LIGHTBIT) (SIZE 15)>";

        assert_eq!(round_trip(text), text);
    }

    #[test]
    fn writing_an_atom_back_out_restores_its_escapes() {
        for text in [
            "A\\ B", "\\,FOO", "\\1", "\\-5", "A\\<B", "A\\\\B", "\\.X", "A\\,B", "A\\;B",
            "FOO!-BAR", "A\\!\\>",
        ] {
            let node = read_one(text);
            assert!(matches!(node.kind, NodeKind::Atom(_)), "{text}");
            assert_eq!(node.to_string(), text);
        }
    }

    #[test]
    fn writing_a_string_back_out_restores_its_escapes() {
        let text = r#""say \"hi\" \\ bye""#;
        assert_eq!(round_trip(text), text);
    }

    #[test]
    fn spans_cover_the_whole_object() {
        let node = read_one("  <GO (A)>");
        let parts = items(&node);

        assert_eq!(node.span, span(2, 10));
        assert_eq!(parts[0].span, span(3, 5));
        assert_eq!(parts[1].span, span(6, 9));
        assert_eq!(items(&parts[1])[0].span, span(7, 8));
    }

    #[test]
    fn a_prefixed_object_spans_the_prefix_and_what_follows() {
        assert_eq!(read_one(" ,HERE").span, span(1, 6));
        assert_eq!(read_one(";<A B>").span, span(0, 6));
        assert_eq!(read_one("#FALSE ()").span, span(0, 9));
    }

    #[test]
    fn a_segment_spans_from_the_bang_and_its_inside_from_after_it() {
        let node = read_one("!<A>");
        let NodeKind::Segment(inner) = &node.kind else {
            panic!("expected a segment");
        };
        assert_eq!(node.span, span(0, 4));
        assert_eq!(inner.span, span(1, 4));

        let node = read_one("!.X");
        let NodeKind::Segment(inner) = &node.kind else {
            panic!("expected a segment");
        };
        assert_eq!(node.span, span(0, 3));
        assert_eq!(inner.span, span(1, 3));
    }

    #[test]
    fn a_closer_with_nothing_open_is_an_error() {
        assert_eq!(
            read_error("<A> )"),
            ReadError::UnexpectedClose {
                found: Bracket::Paren,
                span: span(4, 5)
            }
        );
    }

    #[test]
    fn the_wrong_closer_says_what_was_expected_and_where_it_opened() {
        assert_eq!(
            read_error("<A (B>"),
            ReadError::MismatchedClose {
                expected: Bracket::Paren,
                found: Bracket::Angle,
                span: span(5, 6),
                opened: span(3, 4),
            }
        );
    }

    #[test]
    fn an_unclosed_structure_points_at_where_it_opened() {
        assert_eq!(
            read_error("<A <B C>"),
            ReadError::UnclosedDelimiter {
                bracket: Bracket::Angle,
                span: span(0, 1)
            }
        );
    }

    #[test]
    fn a_prefix_with_nothing_after_it_is_an_error() {
        assert_eq!(
            read_error("<A ,>"),
            ReadError::MissingOperand {
                prefix: ",",
                span: span(3, 4)
            }
        );
        assert!(matches!(
            read_error("'"),
            ReadError::MissingOperand { prefix: "'", .. }
        ));
        assert!(matches!(
            read_error("%%"),
            ReadError::MissingOperand { prefix: "%%", .. }
        ));
        assert!(matches!(
            read_error("!."),
            ReadError::MissingOperand { prefix: "!.", .. }
        ));
    }

    #[test]
    fn a_hash_needs_a_type_name_and_then_a_value() {
        assert!(matches!(
            read_error("#"),
            ReadError::ExpectedTypeName { .. }
        ));
        assert!(matches!(
            read_error("#(A)"),
            ReadError::ExpectedTypeName { .. }
        ));
        assert!(matches!(
            read_error("#DECL"),
            ReadError::MissingOperand { prefix: "#", .. }
        ));
    }

    #[test]
    fn a_number_too_large_to_hold_is_an_error() {
        assert!(matches!(
            read_error("<A 99999999999999999999>"),
            ReadError::NumberOutOfRange { .. }
        ));
    }

    #[test]
    fn templates_are_reported_as_unsupported() {
        assert!(matches!(
            read_error("{A B}"),
            ReadError::UnsupportedTemplate { .. }
        ));
    }

    #[test]
    fn errors_have_a_message_and_a_span() {
        let error = read_error("<A (B>");

        assert_eq!(error.to_string(), "expected `)` but found `>`");
        assert_eq!(error.span(), span(5, 6));
    }

    #[test]
    fn reading_carries_on_after_a_broken_object() {
        let results = read_all("<A (B> C> <D>");

        assert_eq!(results.len(), 2);
        assert!(results[0].is_err());
        assert_eq!(results[1].as_ref().unwrap().to_string(), "<D>");
    }

    #[test]
    fn reading_carries_on_after_a_stray_closer() {
        let results = read_all("<A> > <B>");

        assert_eq!(results.len(), 3);
        assert!(matches!(results[1], Err(ReadError::UnexpectedClose { .. })));
        assert_eq!(results[2].as_ref().unwrap().to_string(), "<B>");
    }

    #[test]
    fn reading_carries_on_after_a_missing_operand() {
        let results = read_all("<A <B ,> C> <D>");

        assert_eq!(results.len(), 2);
        assert!(matches!(results[0], Err(ReadError::MissingOperand { .. })));
        assert_eq!(results[1].as_ref().unwrap().to_string(), "<D>");
    }

    #[test]
    fn reading_carries_on_after_an_unsupported_template() {
        let results = read_all("<A {B <C>} D> <E>");

        assert_eq!(results.len(), 2);
        assert!(matches!(
            results[0],
            Err(ReadError::UnsupportedTemplate { .. })
        ));
        assert_eq!(results[1].as_ref().unwrap().to_string(), "<E>");
    }

    #[test]
    fn reading_carries_on_after_a_bad_token_inside_an_object() {
        let results = read_all("<A ! B> <C>");

        assert_eq!(results.len(), 2);
        assert!(matches!(results[0], Err(ReadError::UnexpectedBang { .. })));
        assert_eq!(results[1].as_ref().unwrap().to_string(), "<C>");
    }

    #[test]
    fn an_unterminated_string_ends_the_read() {
        let results = read_all("<A> <TELL \"oops> <B>");

        assert_eq!(results.len(), 2);
        assert!(matches!(
            results[1],
            Err(ReadError::UnterminatedString { .. })
        ));
    }

    #[test]
    fn absurdly_deep_nesting_is_an_error_and_not_a_crash() {
        let deep = "<".repeat(5000);
        assert!(matches!(
            read_error(&deep),
            ReadError::TooDeeplyNested { .. }
        ));

        let quoted = "'".repeat(5000);
        assert!(matches!(
            read_error(&quoted),
            ReadError::TooDeeplyNested { .. }
        ));
    }

    #[test]
    fn nesting_just_under_the_limit_still_reads() {
        let depth = MAX_NESTING - 1;
        let text = format!("{}X{}", "<".repeat(depth), ">".repeat(depth));

        assert_eq!(read_ok(&text).len(), 1);
    }

    #[test]
    fn the_reader_works_from_a_source_map() {
        let mut map = crate::source::SourceMap::new();
        let file = map.add("game.zil", "<GO>\n<STOP ,NOW>").unwrap();
        let text = map.get(file).unwrap().text();
        let nodes: Vec<_> = Reader::new(file, text).map(Result::unwrap).collect();

        assert_eq!(map.slice(nodes[1].span), Some("<STOP ,NOW>"));
        assert_eq!(
            map.line_col(nodes[1].span),
            Some(crate::source::LineCol { line: 2, column: 1 })
        );
    }
}
