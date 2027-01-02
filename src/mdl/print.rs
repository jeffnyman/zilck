//! Printing, which is how source talks to whoever is compiling it.

use std::io::Write;

use super::value::Value;
use super::{EvalResult, Interp};

impl Interp {
    /// Sets where `PRINC` and its relatives write. Until this is called
    /// that's standard output.
    pub fn set_output(&mut self, output: Box<dyn Write>) {
        self.output = output;
    }

    /// Writes text to the output. If the output can't take it there's
    /// nobody left to tell, so that's ignored.
    fn emit(&mut self, text: &str) {
        let _ = self.output.write_all(text.as_bytes());
    }

    /// Checks the arguments of something that prints one value. A second
    /// argument would be the channel to print on. There's only one place to
    /// print here, so it's accepted and ignored.
    fn printable<'a>(&self, args: &'a [Value]) -> Result<&'a Value, super::MdlError> {
        match args {
            [value] | [value, _] => Ok(value),
            _ => Err(self.wrong_count("1 or 2 arguments", args.len())),
        }
    }
}

/// `<PRINC value>` prints a value for a person to read: a string without
/// its quotes, a character without its `!\`.
pub(super) fn princ(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let value = interp.printable(args)?;
    let text = interp.display_plain(value).to_string();
    interp.emit(&text);
    Ok(value.clone())
}

/// `<PRIN1 value>` prints a value the way it would be written in source.
pub(super) fn prin1(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let value = interp.printable(args)?;
    let text = interp.display(value).to_string();
    interp.emit(&text);
    Ok(value.clone())
}

/// `<PRINT value>` starts a new line, prints a value the way `PRIN1` does,
/// and follows it with a space.
pub(super) fn print(interp: &mut Interp, args: &[Value]) -> EvalResult {
    let value = interp.printable(args)?;
    let text = format!("\n{} ", interp.display(value));
    interp.emit(&text);
    Ok(value.clone())
}

/// `<CRLF>` ends the line.
pub(super) fn crlf(interp: &mut Interp, args: &[Value]) -> EvalResult {
    if args.len() > 1 {
        return Err(interp.wrong_count("at most 1 argument", args.len()).into());
    }
    interp.emit("\n");
    Ok(Value::truth())
}
