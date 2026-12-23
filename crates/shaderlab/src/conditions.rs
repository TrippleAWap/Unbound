//! Preprocessor conditions (`#if`, `#ifdef`, ...) as far as they decide which `#pragma`s count.

use std::collections::HashMap;

/// Macros may name each other in a circle.
const MAX_EXPANSIONS: usize = 32;

/// One `#if` ... `#endif`.
struct Block {
    enclosing: bool,
    /// A branch was already taken, so later ones are not.
    decided: bool,
    active: bool,
}

/// Follows a program's text line by line.
pub(crate) struct Conditions {
    macros: HashMap<String, String>,
    blocks: Vec<Block>,
}

impl Conditions {
    pub(crate) fn new(defines: &[(String, String)]) -> Self {
        Self {
            macros: defines.iter().cloned().collect(),
            blocks: Vec::new(),
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.blocks.last().is_none_or(|b| b.active)
    }

    /// Reads a line without its `#`.
    pub(crate) fn directive(&mut self, line: &str) {
        let line = line.trim();
        let end = line.find(|c| !is_word(c)).unwrap_or(line.len());
        let (name, rest) = (&line[..end], line[end..].trim());
        match name {
            "if" => self.open(|c| c.holds(rest)),
            "ifdef" => self.open(|c| c.macros.contains_key(rest)),
            "ifndef" => self.open(|c| !c.macros.contains_key(rest)),
            "elif" => self.next_branch(|c| c.holds(rest)),
            "else" => self.next_branch(|_| true),
            "endif" => {
                self.blocks.pop();
            }
            "define" if self.active() => {
                let end = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
                let (name, value) = rest.split_at(end);
                self.macros.insert(name.into(), value.trim().into());
            }
            "undef" if self.active() => {
                self.macros.remove(rest);
            }
            _ => {}
        }
    }

    fn open(&mut self, condition: impl Fn(&Self) -> bool) {
        let enclosing = self.active();
        let active = enclosing && condition(self);
        self.blocks.push(Block {
            enclosing,
            decided: active,
            active,
        });
    }

    fn next_branch(&mut self, condition: impl Fn(&Self) -> bool) {
        let Some(block) = self.blocks.last() else {
            return;
        };
        let active = block.enclosing && !block.decided && condition(self);
        let block = self.blocks.last_mut().expect("just seen");
        block.active = active;
        block.decided |= active;
    }

    /// A condition that can't be read counts as met: a variant too many does no harm.
    fn holds(&self, expression: &str) -> bool {
        self.value(expression, 0).is_none_or(|v| v != 0)
    }

    fn value(&self, expression: &str, expansions: usize) -> Option<i64> {
        let mut parser = Parser {
            conditions: self,
            tokens: tokens(expression)?,
            at: 0,
            expansions,
        };
        let value = parser.binary(0)?;
        (parser.at == parser.tokens.len()).then_some(value)
    }
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

const OPERATORS: &[&str] = &[
    "||", "&&", "==", "!=", "<=", ">=", "<<", ">>", "<", ">", "|", "^", "&", "+", "-", "*", "/",
    "%", "!", "~", "(", ")",
];

fn tokens(text: &str) -> Option<Vec<&str>> {
    let mut tokens = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        let length = if is_word(first) {
            rest.find(|c| !is_word(c)).unwrap_or(rest.len())
        } else {
            OPERATORS.iter().find(|o| rest.starts_with(**o))?.len()
        };
        tokens.push(&rest[..length]);
        rest = rest[length..].trim_start();
    }
    Some(tokens)
}

fn precedence(operator: &str) -> Option<u32> {
    Some(match operator {
        "||" => 1,
        "&&" => 2,
        "|" => 3,
        "^" => 4,
        "&" => 5,
        "==" | "!=" => 6,
        "<" | ">" | "<=" | ">=" => 7,
        "<<" | ">>" => 8,
        "+" | "-" => 9,
        "*" | "/" | "%" => 10,
        _ => return None,
    })
}

fn apply(operator: &str, a: i64, b: i64) -> Option<i64> {
    Some(match operator {
        "||" => i64::from(a != 0 || b != 0),
        "&&" => i64::from(a != 0 && b != 0),
        "|" => a | b,
        "^" => a ^ b,
        "&" => a & b,
        "==" => i64::from(a == b),
        "!=" => i64::from(a != b),
        "<" => i64::from(a < b),
        ">" => i64::from(a > b),
        "<=" => i64::from(a <= b),
        ">=" => i64::from(a >= b),
        "<<" => a.checked_shl(u32::try_from(b).ok()?)?,
        ">>" => a.checked_shr(u32::try_from(b).ok()?)?,
        "+" => a.checked_add(b)?,
        "-" => a.checked_sub(b)?,
        "*" => a.checked_mul(b)?,
        "/" => a.checked_div(b)?,
        "%" => a.checked_rem(b)?,
        _ => return None,
    })
}

fn number(text: &str) -> Option<i64> {
    let digits = text.trim_end_matches(['u', 'U', 'l', 'L']);
    match digits.strip_prefix("0x").or(digits.strip_prefix("0X")) {
        Some(hex) => i64::from_str_radix(hex, 16).ok(),
        None => digits.parse().ok(),
    }
}

struct Parser<'a> {
    conditions: &'a Conditions,
    tokens: Vec<&'a str>,
    at: usize,
    expansions: usize,
}

impl<'a> Parser<'a> {
    fn next(&mut self) -> Option<&'a str> {
        let token = self.tokens.get(self.at).copied();
        self.at += 1;
        token
    }

    fn accept(&mut self, token: &str) -> bool {
        let found = self.tokens.get(self.at) == Some(&token);
        self.at += usize::from(found);
        found
    }

    /// Operators that bind tighter than `outer`.
    fn binary(&mut self, outer: u32) -> Option<i64> {
        let mut left = self.unary()?;
        while let Some(operator) = self.tokens.get(self.at).copied() {
            let Some(own) = precedence(operator).filter(|p| *p > outer) else {
                break;
            };
            self.at += 1;
            left = apply(operator, left, self.binary(own)?)?;
        }
        Some(left)
    }

    fn unary(&mut self) -> Option<i64> {
        match self.next()? {
            "!" => Some(i64::from(self.unary()? == 0)),
            "-" => self.unary()?.checked_neg(),
            "+" => self.unary(),
            "~" => Some(!self.unary()?),
            "(" => {
                let inner = self.binary(0)?;
                self.accept(")").then_some(inner)
            }
            "defined" => {
                let in_brackets = self.accept("(");
                let known = self.conditions.macros.contains_key(self.next()?);
                (!in_brackets || self.accept(")")).then_some(i64::from(known))
            }
            word if word.starts_with(|c: char| c.is_ascii_digit()) => number(word),
            word if word.starts_with(is_word) => match self.conditions.macros.get(word) {
                None => Some(0),
                Some(_) if self.expansions == MAX_EXPANSIONS => None,
                Some(value) => self.conditions.value(value, self.expansions + 1),
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds(expression: &str) -> bool {
        let defines = [
            ("ONE", "1"),
            ("TWO", "(ONE + 1)"),
            ("EMPTY", ""),
            ("LOOP", "LOOP"),
        ];
        let defines = defines.map(|(k, v)| (k.to_string(), v.to_string()));
        Conditions::new(&defines).holds(expression)
    }

    #[test]
    fn conditions_are_worked_out_like_in_c() {
        for met in [
            "TWO == 2",
            "defined(EMPTY) && !defined OTHER",
            "OTHER == 0",
            "1 + 2 * 3 == 7",
            "10 - 4 - 3 == 3",
            "0 && 1 || 1",
            "0x10 >= 16u",
        ] {
            assert!(holds(met), "{met}");
        }
        for unmet in [
            "OTHER",
            "TWO < 2",
            "!(ONE || TWO)",
            "defined(ONE) && TWO != 2",
        ] {
            assert!(!holds(unmet), "{unmet}");
        }
    }

    #[test]
    fn what_cannot_be_read_counts_as_met() {
        for unread in ["LOOP", "FN(1)", "1 / 0", "EMPTY", "(1", "\"text\""] {
            assert!(holds(unread), "{unread}");
        }
    }
}
