//! ShaderLab tokens. Program blocks are captured raw, so HLSL is never tokenized here.

use crate::{Error, ProgramBlock, Result};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok {
    Word(String),
    Number(f32),
    Str(String),
    Open,
    Close,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Eq,
    /// A program block and whether it is an include block (`CGINCLUDE`/`HLSLINCLUDE`).
    Program(ProgramBlock, bool),
    Eof,
}

pub(crate) struct Lexer<'a> {
    s: &'a str,
    pos: usize,
    line: u32,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(s: &'a str) -> Self {
        Self {
            s: s.strip_prefix('\u{feff}').unwrap_or(s),
            pos: 0,
            line: 1,
        }
    }

    fn err<T>(&self, message: impl Into<String>) -> Result<T> {
        Err(Error {
            line: self.line,
            message: message.into(),
        })
    }

    fn peek_byte(&self) -> Option<u8> {
        self.s.as_bytes().get(self.pos).copied()
    }

    fn advance(&mut self, n: usize) {
        self.line += self.s[self.pos..self.pos + n].matches('\n').count() as u32;
        self.pos += n;
    }

    fn skip_space(&mut self) -> Result<()> {
        loop {
            let rest = &self.s[self.pos..];
            if let Some(c) = rest.chars().next()
                && c.is_whitespace()
            {
                self.advance(c.len_utf8());
            } else if rest.starts_with("//") || rest.starts_with("#LINE") {
                // `#LINE n`: line marker in Unity's generated surface shader code.
                self.advance(rest.find('\n').unwrap_or(rest.len()));
            } else if let Some(body) = rest.strip_prefix("/*") {
                match body.find("*/") {
                    Some(i) => self.advance(i + 4),
                    None => return self.err("unterminated comment"),
                }
            } else {
                return Ok(());
            }
        }
    }

    /// Raw text up to (and consuming) `end`, for property attributes.
    pub(crate) fn raw_until(&mut self, end: char) -> Result<String> {
        let rest = &self.s[self.pos..];
        match rest.find(end) {
            Some(i) => {
                let text = rest[..i].to_string();
                self.advance(i + end.len_utf8());
                Ok(text)
            }
            None => self.err(format!("missing `{end}`")),
        }
    }

    pub(crate) fn next(&mut self) -> Result<(Tok, u32)> {
        self.skip_space()?;
        let line = self.line;
        let Some(c) = self.peek_byte() else {
            return Ok((Tok::Eof, line));
        };
        let single = match c {
            b'{' => Some(Tok::Open),
            b'}' => Some(Tok::Close),
            b'(' => Some(Tok::LParen),
            b')' => Some(Tok::RParen),
            b'[' => Some(Tok::LBracket),
            b']' => Some(Tok::RBracket),
            b',' => Some(Tok::Comma),
            b'=' => Some(Tok::Eq),
            _ => None,
        };
        if let Some(t) = single {
            self.advance(1);
            return Ok((t, line));
        }
        let rest = &self.s[self.pos..];
        if c == b'"' {
            return match rest[1..].find('"') {
                Some(i) => {
                    let s = rest[1..1 + i].to_string();
                    self.advance(i + 2);
                    Ok((Tok::Str(s), line))
                }
                None => self.err("unterminated string"),
            };
        }
        let digit_at = |i: usize| rest.as_bytes().get(i).is_some_and(u8::is_ascii_digit);
        let signed = c == b'-' || c == b'+';
        let skip = usize::from(signed);
        if digit_at(skip) || (rest.as_bytes().get(skip) == Some(&b'.') && digit_at(skip + 1)) {
            let b = rest.as_bytes();
            let mut i = usize::from(c == b'-' || c == b'+');
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            if i < b.len()
                && (b[i] == b'e' || b[i] == b'E')
                && b.get(i + 1)
                    .is_some_and(|d| d.is_ascii_digit() || *d == b'-' || *d == b'+')
            {
                i += 2;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let text = &rest[..i];
            let n: f32 = match text.parse() {
                Ok(n) => n,
                Err(_) => return self.err(format!("bad number `{text}`")),
            };
            self.advance(i);
            return Ok((Tok::Number(n), line));
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let len = rest
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                .unwrap_or(rest.len());
            let word = &rest[..len];
            let block = match word {
                "CGPROGRAM" => Some((false, false, "ENDCG")),
                "CGINCLUDE" => Some((false, true, "ENDCG")),
                "HLSLPROGRAM" => Some((true, false, "ENDHLSL")),
                "HLSLINCLUDE" => Some((true, true, "ENDHLSL")),
                "GLSLPROGRAM" | "GLSLINCLUDE" => {
                    // OpenGL-only code, never used for d3d11: skipped whole.
                    self.advance(len);
                    let Some(i) = self.s[self.pos..].find("ENDGLSL") else {
                        return self.err("missing ENDGLSL");
                    };
                    self.advance(i + "ENDGLSL".len());
                    return self.next();
                }
                _ => None,
            };
            self.advance(len);
            if let Some((hlsl, include, end)) = block {
                let rest = &self.s[self.pos..];
                let Some(i) = rest.find(end) else {
                    return self.err(format!("missing {end}"));
                };
                let text = rest[..i].to_string();
                let text_line = self.line;
                self.advance(i + end.len());
                return Ok((
                    Tok::Program(
                        ProgramBlock {
                            hlsl,
                            text,
                            line: text_line,
                        },
                        include,
                    ),
                    line,
                ));
            }
            return Ok((Tok::Word(word.to_string()), line));
        }
        // Fixed-function combiner operators (`combine texture * primary`).
        if matches!(c, b'*' | b'+' | b'-' | b'/') {
            self.advance(1);
            return Ok((Tok::Word((c as char).to_string()), line));
        }
        self.err(format!("unexpected character `{}`", c as char))
    }
}
