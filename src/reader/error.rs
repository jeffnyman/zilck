//! What can go wrong while reading ZIL source.

use thiserror::Error;

use super::lexer::Bracket;
use crate::source::Span;

/// A problem found while turning source text into syntax.
///
/// Every variant carries the span of the text at fault.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReadError {
    #[error("this string is never closed")]
    UnterminatedString { span: Span },

    #[error("a character literal needs a character after `!\\`")]
    UnterminatedCharacter { span: Span },

    #[error("a backslash needs a character after it")]
    DanglingEscape { span: Span },

    #[error("`!` has to be followed by `<`, `[`, `.`, `,`, `'`, `\\`, or a closing bracket")]
    UnexpectedBang { span: Span },

    #[error("this number is too large to read")]
    NumberOutOfRange { span: Span },

    #[error("found `{}` with nothing open to close", .found.close())]
    UnexpectedClose { found: Bracket, span: Span },

    #[error("expected `{}` but found `{}`", .expected.close(), .found.close())]
    MismatchedClose {
        expected: Bracket,
        found: Bracket,
        span: Span,
        /// Where the bracket that should have been closed was opened.
        opened: Span,
    },

    #[error("this `{}` is never closed", .bracket.open())]
    UnclosedDelimiter { bracket: Bracket, span: Span },

    #[error("`{prefix}` needs something after it")]
    MissingOperand { prefix: &'static str, span: Span },

    #[error("`#` needs a type name after it")]
    ExpectedTypeName { span: Span },

    #[error("`{{...}}` templates aren't supported")]
    UnsupportedTemplate { span: Span },

    #[error("this is nested too deeply to read")]
    TooDeeplyNested { span: Span },
}

impl ReadError {
    /// Where in the source the problem is.
    pub fn span(&self) -> Span {
        match self {
            Self::UnterminatedString { span }
            | Self::UnterminatedCharacter { span }
            | Self::DanglingEscape { span }
            | Self::UnexpectedBang { span }
            | Self::NumberOutOfRange { span }
            | Self::UnexpectedClose { span, .. }
            | Self::MismatchedClose { span, .. }
            | Self::UnclosedDelimiter { span, .. }
            | Self::MissingOperand { span, .. }
            | Self::ExpectedTypeName { span }
            | Self::UnsupportedTemplate { span }
            | Self::TooDeeplyNested { span } => *span,
        }
    }
}
