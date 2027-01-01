//! Splits ZIL source text into tokens.
//!
//! Tokens carry a kind and a span and nothing else. The text behind an atom,
//! number, string, or character is decoded on demand with the `decode_*`
//! functions, so a tool that only wants to color source never pays for it.

use super::error::ReadError;
use crate::source::{FileId, Span};

/// The four kinds of bracket ZIL source uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bracket {
    /// `<` and `>`
    Angle,
    /// `(` and `)`
    Paren,
    /// `[` and `]`
    Square,
    /// `{` and `}`
    Brace,
}

impl Bracket {
    /// The character that opens this kind of bracket.
    pub fn open(self) -> char {
        match self {
            Self::Angle => '<',
            Self::Paren => '(',
            Self::Square => '[',
            Self::Brace => '{',
        }
    }

    /// The character that closes this kind of bracket.
    pub fn close(self) -> char {
        match self {
            Self::Angle => '>',
            Self::Paren => ')',
            Self::Square => ']',
            Self::Brace => '}',
        }
    }

    fn from_open(ch: char) -> Option<Self> {
        match ch {
            '<' => Some(Self::Angle),
            '(' => Some(Self::Paren),
            '[' => Some(Self::Square),
            '{' => Some(Self::Brace),
            _ => None,
        }
    }

    fn from_close(ch: char) -> Option<Self> {
        match ch {
            '>' => Some(Self::Angle),
            ')' => Some(Self::Paren),
            ']' => Some(Self::Square),
            '}' => Some(Self::Brace),
            _ => None,
        }
    }
}

/// What a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    /// An opening bracket.
    Open(Bracket),
    /// A closing bracket, with or without a `!` in front of it.
    Close(Bracket),
    /// `!<`, which opens a segment.
    SegmentOpen,
    /// `![`, which opens a uniform vector.
    UVectorOpen,
    /// `.`, the local value prefix.
    Dot,
    /// `,`, the global value prefix.
    Comma,
    /// `'`, the quote prefix.
    Quote,
    /// `!.`, a segment of a local value.
    BangDot,
    /// `!,`, a segment of a global value.
    BangComma,
    /// `!'`, a segment of something quoted.
    BangQuote,
    /// `%`, evaluate at read time.
    Percent,
    /// `%%`, evaluate at read time and throw the result away.
    PercentPercent,
    /// `;`, which comments out whatever comes next.
    Semicolon,
    /// `#`, which gives whatever comes next a type.
    Hash,
    Atom,
    Number,
    String,
    /// A character literal such as `!\A`.
    Char,
}

/// One token: what it is and where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

/// Walks source text and hands back tokens one at a time.
///
/// After an error the lexer carries on from just past the trouble, so one bad
/// token doesn't hide everything after it.
#[derive(Debug, Clone)]
pub struct Lexer<'a> {
    file: FileId,
    text: &'a str,
    pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(file: FileId, text: &'a str) -> Self {
        Self { file, text, pos: 0 }
    }

    /// The text behind a token.
    pub fn slice(&self, span: Span) -> &'a str {
        self.text.get(span.range()).unwrap_or("")
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn peek_second(&self) -> Option<char> {
        self.rest().chars().nth(1)
    }

    fn rest(&self) -> &'a str {
        self.text.get(self.pos..).unwrap_or("")
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn span_from(&self, start: usize) -> Span {
        Span::new(self.file, start, self.pos)
    }

    fn skip_separators(&mut self) {
        while self.peek().is_some_and(is_separator) {
            self.bump();
        }
    }

    fn bang(&mut self, start: usize) -> Result<TokenKind, ReadError> {
        let kind = match self.peek() {
            Some('<') => TokenKind::SegmentOpen,
            Some('[') => TokenKind::UVectorOpen,
            Some('.') => TokenKind::BangDot,
            Some(',') => TokenKind::BangComma,
            Some('\'') => TokenKind::BangQuote,
            Some('>') => TokenKind::Close(Bracket::Angle),
            Some(')') => TokenKind::Close(Bracket::Paren),
            Some(']') => TokenKind::Close(Bracket::Square),
            Some('\\') => {
                self.bump();
                return match self.bump() {
                    Some(_) => Ok(TokenKind::Char),
                    None => Err(ReadError::UnterminatedCharacter {
                        span: self.span_from(start),
                    }),
                };
            }
            _ => {
                return Err(ReadError::UnexpectedBang {
                    span: self.span_from(start),
                });
            }
        };
        self.bump();
        Ok(kind)
    }

    fn string(&mut self, start: usize) -> Result<TokenKind, ReadError> {
        let unterminated = ReadError::UnterminatedString {
            span: Span::new(self.file, start, start + 1),
        };
        loop {
            match self.bump() {
                Some('"') => return Ok(TokenKind::String),
                Some('\\') => {
                    if self.bump().is_none() {
                        return Err(unterminated);
                    }
                }
                Some(_) => {}
                None => return Err(unterminated),
            }
        }
    }

    /// Reads the rest of an atom or number whose first character, `first`,
    /// has already been consumed.
    fn word(&mut self, start: usize, first: char) -> Result<TokenKind, ReadError> {
        let mut escaped = false;
        if first == '\\' {
            escaped = true;
            self.escaped_char(start)?;
        }

        loop {
            match self.peek() {
                None => break,
                Some(ch) if ends_word(ch) => break,
                Some('!') if self.peek_second().is_some_and(|ch| ")>]".contains(ch)) => break,
                Some('\\') => {
                    self.bump();
                    escaped = true;
                    self.escaped_char(start)?;
                }
                Some(_) => {
                    self.bump();
                }
            }
        }

        // A backslash anywhere makes it an atom, which is how you write an
        // atom whose name would otherwise read as a number.
        if !escaped && is_number(self.slice(self.span_from(start))) {
            Ok(TokenKind::Number)
        } else {
            Ok(TokenKind::Atom)
        }
    }

    fn escaped_char(&mut self, start: usize) -> Result<(), ReadError> {
        match self.bump() {
            Some(_) => Ok(()),
            None => Err(ReadError::DanglingEscape {
                span: self.span_from(start),
            }),
        }
    }
}

impl Iterator for Lexer<'_> {
    type Item = Result<Token, ReadError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.skip_separators();
        let start = self.pos;
        let ch = self.bump()?;

        let kind = if let Some(bracket) = Bracket::from_open(ch) {
            Ok(TokenKind::Open(bracket))
        } else if let Some(bracket) = Bracket::from_close(ch) {
            Ok(TokenKind::Close(bracket))
        } else {
            match ch {
                '.' => Ok(TokenKind::Dot),
                ',' => Ok(TokenKind::Comma),
                '\'' => Ok(TokenKind::Quote),
                ';' => Ok(TokenKind::Semicolon),
                '#' => Ok(TokenKind::Hash),
                '%' => {
                    if self.peek() == Some('%') {
                        self.bump();
                        Ok(TokenKind::PercentPercent)
                    } else {
                        Ok(TokenKind::Percent)
                    }
                }
                '"' => self.string(start),
                '!' => self.bang(start),
                _ => self.word(start, ch),
            }
        };

        Some(kind.map(|kind| Token {
            kind,
            span: self.span_from(start),
        }))
    }
}

/// Whitespace and control characters separate tokens. Control characters are
/// included because Infocom's files use form feeds as page breaks.
fn is_separator(ch: char) -> bool {
    ch.is_whitespace() || ch.is_control()
}

/// Whether a character ends the atom or number before it.
///
/// Besides whitespace and brackets, that's the prefix characters `,` `#` `'`
/// `;` and `%`, which start a new object wherever they turn up. A `.` is the
/// odd one out: it only counts as a prefix at the start of an object, so
/// `A.B` is a single atom.
fn ends_word(ch: char) -> bool {
    is_separator(ch)
        || ",#';%\"".contains(ch)
        || Bracket::from_open(ch).is_some()
        || Bracket::from_close(ch).is_some()
}

/// Whether the text of a word reads as a number: decimal like `42`, `-7`, or
/// `+7`, or octal between asterisks like `*377*`.
fn is_number(text: &str) -> bool {
    if let Some(octal) = octal_digits(text) {
        return !octal.is_empty() && octal.bytes().all(|byte| (b'0'..=b'7').contains(&byte));
    }
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

fn octal_digits(text: &str) -> Option<&str> {
    text.strip_prefix('*')?.strip_suffix('*')
}

/// The value of a number token, or `None` if it's too large to hold.
pub fn decode_number(text: &str) -> Option<i64> {
    match octal_digits(text) {
        Some(octal) => i64::from_str_radix(octal, 8).ok(),
        None => text.parse().ok(),
    }
}

/// The name of an atom token, with the backslash escapes resolved.
pub fn decode_atom(text: &str) -> String {
    unescape(text)
}

/// The contents of a string token, without the quotes and with the backslash
/// escapes resolved.
pub fn decode_string(text: &str) -> String {
    let inner = text.strip_prefix('"').unwrap_or(text);
    let inner = inner.strip_suffix('"').unwrap_or(inner);
    unescape(inner)
}

/// The character of a character token such as `!\A`.
pub fn decode_char(text: &str) -> Option<char> {
    text.strip_prefix("!\\")?.chars().next()
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Whether a character has to be escaped to appear in an atom's name at the
/// given position. `next` is the character after it, if any.
pub(super) fn needs_escape(ch: char, is_first: bool, next: Option<char>) -> bool {
    ch == '\\'
        || ends_word(ch)
        || (is_first && ".!".contains(ch))
        || (ch == '!' && next.is_some_and(|next| ")>]".contains(next)))
}

/// Whether an atom with this name would read back as a number unless escaped.
pub(super) fn looks_like_number(name: &str) -> bool {
    is_number(name)
}

#[cfg(test)]
mod tests {
    use super::TokenKind::*;
    use super::*;

    fn lex(text: &str) -> Vec<Result<Token, ReadError>> {
        Lexer::new(FileId::new(0), text).collect()
    }

    fn kinds(text: &str) -> Vec<TokenKind> {
        lex(text)
            .into_iter()
            .map(|token| token.expect("expected a clean lex").kind)
            .collect()
    }

    fn texts(text: &str) -> Vec<&str> {
        let lexer = Lexer::new(FileId::new(0), text);
        lex(text)
            .into_iter()
            .map(|token| lexer.slice(token.expect("expected a clean lex").span))
            .collect()
    }

    #[test]
    fn brackets_come_out_as_open_and_close() {
        assert_eq!(
            kinds("< > ( ) [ ] { }"),
            [
                Open(Bracket::Angle),
                Close(Bracket::Angle),
                Open(Bracket::Paren),
                Close(Bracket::Paren),
                Open(Bracket::Square),
                Close(Bracket::Square),
                Open(Bracket::Brace),
                Close(Bracket::Brace),
            ]
        );
    }

    #[test]
    fn a_form_splits_into_its_pieces() {
        assert_eq!(
            texts("<TELL \"Hello\" CR>"),
            ["<", "TELL", "\"Hello\"", "CR", ">"]
        );
        assert_eq!(
            kinds("<TELL \"Hello\" CR>"),
            [
                Open(Bracket::Angle),
                Atom,
                String,
                Atom,
                Close(Bracket::Angle)
            ]
        );
    }

    #[test]
    fn brackets_end_an_atom_without_needing_a_space() {
        assert_eq!(
            texts("<RTRUE>(A)[B]"),
            ["<", "RTRUE", ">", "(", "A", ")", "[", "B", "]"]
        );
        assert_eq!(texts("FOO\"bar\""), ["FOO", "\"bar\""]);
    }

    #[test]
    fn prefixes_are_their_own_tokens() {
        assert_eq!(kinds(".X ,Y 'Z"), [Dot, Atom, Comma, Atom, Quote, Atom]);
        assert_eq!(
            kinds("%<A> %%<B>"),
            [
                Percent,
                Open(Bracket::Angle),
                Atom,
                Close(Bracket::Angle),
                PercentPercent,
                Open(Bracket::Angle),
                Atom,
                Close(Bracket::Angle),
            ]
        );
        assert_eq!(kinds(";X #DECL"), [Semicolon, Atom, Hash, Atom]);
    }

    #[test]
    fn bang_forms_are_recognized() {
        assert_eq!(kinds("!<"), [SegmentOpen]);
        assert_eq!(kinds("!["), [UVectorOpen]);
        assert_eq!(kinds("!.X !,Y"), [BangDot, Atom, BangComma, Atom]);
        assert_eq!(kinds("!'Z"), [BangQuote, Atom]);
        assert_eq!(kinds("!\\A"), [Char]);
    }

    #[test]
    fn a_bang_before_a_closer_is_part_of_the_closer() {
        assert_eq!(
            kinds("!> !) !]"),
            [
                Close(Bracket::Angle),
                Close(Bracket::Paren),
                Close(Bracket::Square)
            ]
        );
        assert_eq!(texts("![A B!]"), ["![", "A", "B", "!]"]);
    }

    #[test]
    fn a_bang_inside_an_atom_stays_in_the_atom() {
        // This is how an atom names the oblist it lives in.
        assert_eq!(texts("FOO!-BAR"), ["FOO!-BAR"]);
        assert_eq!(kinds("FOO!-BAR"), [Atom]);
    }

    #[test]
    fn a_stray_bang_is_an_error_and_lexing_carries_on() {
        let tokens = lex("! FOO");

        assert!(matches!(tokens[0], Err(ReadError::UnexpectedBang { .. })));
        assert_eq!(tokens[1].as_ref().unwrap().kind, Atom);
    }

    #[test]
    fn typical_zil_atoms_are_single_tokens() {
        for atom in [
            "P?LDESC",
            "V-TAKE",
            "PRSO?",
            "1ST?",
            "=",
            "W?THE",
            "T",
            "C-ENABLED?",
            "+",
            "-",
            "*",
        ] {
            assert_eq!(kinds(atom), [Atom], "{atom}");
            assert_eq!(texts(atom), [atom]);
        }
    }

    /// A `.` is only a prefix at the start of an object. Anywhere else in an
    /// atom it's an ordinary character.
    #[test]
    fn a_dot_inside_an_atom_is_ordinary() {
        for atom in ["A.B", "A.or.B", "1.2.345", "P-IT.OBJECT"] {
            assert_eq!(texts(atom), [atom]);
            assert_eq!(kinds(atom), [Atom], "{atom}");
        }
    }

    /// The other prefix characters are separators: they end an atom and start
    /// a new object, with or without a space in between.
    #[test]
    fn other_prefix_characters_end_an_atom() {
        assert_eq!(texts("A,B"), ["A", ",", "B"]);
        assert_eq!(kinds("A,B"), [Atom, Comma, Atom]);
        assert_eq!(kinds("A'B"), [Atom, Quote, Atom]);
        assert_eq!(kinds("A;B"), [Atom, Semicolon, Atom]);
        assert_eq!(kinds("A%B"), [Atom, Percent, Atom]);
        assert_eq!(kinds("A%%B"), [Atom, PercentPercent, Atom]);
        assert_eq!(kinds("A#B"), [Atom, Hash, Atom]);
        assert_eq!(kinds("12,B"), [Number, Comma, Atom]);
    }

    #[test]
    fn a_backslash_keeps_a_separator_inside_an_atom() {
        assert_eq!(texts("A\\,B"), ["A\\,B"]);
        assert_eq!(kinds("A\\;B"), [Atom]);
        assert_eq!(decode_atom("A\\,B"), "A,B");
    }

    #[test]
    fn decimal_numbers_are_numbers() {
        for number in ["0", "42", "-7", "+7", "65535"] {
            assert_eq!(kinds(number), [Number], "{number}");
        }
        assert_eq!(decode_number("42"), Some(42));
        assert_eq!(decode_number("-7"), Some(-7));
        assert_eq!(decode_number("+7"), Some(7));
    }

    #[test]
    fn octal_numbers_sit_between_asterisks() {
        assert_eq!(kinds("*377*"), [Number]);
        assert_eq!(decode_number("*377*"), Some(255));
        assert_eq!(decode_number("*0*"), Some(0));
    }

    #[test]
    fn things_that_only_resemble_numbers_are_atoms() {
        for atom in [
            "*8*", "**", "*", "-", "+", "1ST", "--5", "+-5", "5-", "*12", "12*",
        ] {
            assert_eq!(kinds(atom), [Atom], "{atom}");
        }
    }

    #[test]
    fn a_backslash_makes_a_number_into_an_atom() {
        assert_eq!(kinds("\\1"), [Atom]);
        assert_eq!(kinds("1\\2"), [Atom]);
        assert_eq!(decode_atom("\\1"), "1");
    }

    #[test]
    fn a_number_too_large_to_hold_decodes_to_none() {
        assert_eq!(kinds("99999999999999999999"), [Number]);
        assert_eq!(decode_number("99999999999999999999"), None);
    }

    #[test]
    fn backslashes_escape_anything_in_an_atom() {
        assert_eq!(texts("A\\ B C"), ["A\\ B", "C"]);
        assert_eq!(decode_atom("A\\ B"), "A B");
        assert_eq!(texts("\\,FOO"), ["\\,FOO"]);
        assert_eq!(kinds("\\,FOO"), [Atom]);
        assert_eq!(decode_atom("\\,FOO"), ",FOO");
        assert_eq!(decode_atom("A\\<B"), "A<B");
    }

    #[test]
    fn a_backslash_at_the_end_of_the_file_is_an_error() {
        assert!(matches!(
            lex("FOO\\")[0],
            Err(ReadError::DanglingEscape { .. })
        ));
        assert!(matches!(
            lex("\\")[0],
            Err(ReadError::DanglingEscape { .. })
        ));
    }

    #[test]
    fn strings_keep_everything_up_to_the_closing_quote() {
        assert_eq!(texts("\"a <b> ;c\""), ["\"a <b> ;c\""]);
        assert_eq!(decode_string("\"a <b> ;c\""), "a <b> ;c");
    }

    #[test]
    fn strings_can_span_lines() {
        let text = "\"line one\nline two\"";

        assert_eq!(kinds(text), [String]);
        assert_eq!(decode_string(text), "line one\nline two");
    }

    #[test]
    fn strings_can_hold_escaped_quotes_and_backslashes() {
        let text = r#""say \"hi\" \\ bye""#;

        assert_eq!(kinds(text), [String]);
        assert_eq!(decode_string(text), r#"say "hi" \ bye"#);
    }

    #[test]
    fn an_unterminated_string_points_at_its_opening_quote() {
        let tokens = lex("<TELL \"oops>");
        let error = tokens[2].as_ref().unwrap_err();

        assert_eq!(
            *error,
            ReadError::UnterminatedString {
                span: Span::new(FileId::new(0), 6, 7)
            }
        );
        assert_eq!(tokens.len(), 3);
    }

    #[test]
    fn character_literals_take_exactly_one_character() {
        assert_eq!(
            texts("!\\A !\\  !\\\" !\\>X"),
            ["!\\A", "!\\ ", "!\\\"", "!\\>", "X"]
        );
        assert_eq!(decode_char("!\\A"), Some('A'));
        assert_eq!(decode_char("!\\ "), Some(' '));
        assert_eq!(decode_char("!\\\u{e9}"), Some('\u{e9}'));
    }

    #[test]
    fn a_character_literal_cut_off_by_the_end_of_the_file_is_an_error() {
        assert!(matches!(
            lex("!\\")[0],
            Err(ReadError::UnterminatedCharacter { .. })
        ));
    }

    #[test]
    fn form_feeds_and_other_control_characters_separate_tokens() {
        assert_eq!(texts("A\u{c}B\tC\r\nD\u{1a}"), ["A", "B", "C", "D"]);
    }

    #[test]
    fn spans_are_byte_offsets_into_the_text() {
        let tokens = lex("  <GO>");
        let spans: Vec<_> = tokens
            .into_iter()
            .map(|token| {
                let span = token.unwrap().span;
                (span.start, span.end)
            })
            .collect();

        assert_eq!(spans, [(2, 3), (3, 5), (5, 6)]);
    }

    #[test]
    fn empty_and_blank_input_produce_no_tokens() {
        assert!(lex("").is_empty());
        assert!(lex("  \n\t ").is_empty());
    }
}
