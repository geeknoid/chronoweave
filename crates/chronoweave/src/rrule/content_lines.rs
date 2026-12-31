use ::core::fmt::{self, Write};

/// RFC 5545 content with CRLF endings and physical lines of at most 75 octets.
///
/// Folding preserves UTF-8 characters and does not allocate.
#[derive(Clone, Copy, Debug)]
pub struct ContentLines<D> {
    description: D,
}

impl<D> ContentLines<D> {
    pub(super) const fn new(description: D) -> Self {
        Self { description }
    }
}

impl<D: fmt::Display> fmt::Display for ContentLines<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            FoldingWriter {
                formatter: f,
                column: 0
            },
            "{}",
            self.description
        )
    }
}

struct FoldingWriter<'a, 'b> {
    formatter: &'a mut fmt::Formatter<'b>,
    column: usize,
}

impl Write for FoldingWriter<'_, '_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for character in s.chars() {
            if character == '\n' {
                self.formatter.write_str("\r\n")?;
                self.column = 0;
            } else {
                if self.column + character.len_utf8() > 75 {
                    self.formatter.write_str("\r\n ")?;
                    self.column = 1;
                }
                self.formatter.write_char(character)?;
                self.column += character.len_utf8();
            }
        }
        Ok(())
    }
}
