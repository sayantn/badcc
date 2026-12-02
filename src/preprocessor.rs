use std::path::PathBuf;

use self::filestream::FileStream;
use self::macros::MacroExpansionCtx;
use crate::QuotedKind;
use crate::{PpTokenKind::*, Span};

mod filestream;
mod macros;

#[derive(Debug)]
pub struct Preprocessor {
    stream: FileStream,

    macro_ctx: MacroExpansionCtx,
    include_paths: Vec<PathBuf>,
}

impl Preprocessor {
    //! Preprocessor Directives

    fn line(&mut self, span: Span) {
        let line = if let Some(token) = self.stream.next_on_line() {
            if let Number(line) = token.kind
                && let Ok(line) = line.as_str().parse()
            {
                line
            } else {
                token.span.emit_fatal(&format!(
                    "`{token}` after `#line` is not a positive integer"
                ))
            }
        } else {
            span.emit_fatal("unexpected end of line after `#line`")
        };

        if let Some(token) = self.stream.next_on_line() {
            if let Quoted(QuotedKind::String, file) = token.kind {
                self.stream.current_mut().set_file(file);
            } else {
                token
                    .span
                    .emit_fatal(&format!("{token} is not a valid filename"))
            }
        }

        self.stream.current_mut().set_line(line);
    }
}
