// MIT License
//
// Copyright (c) 2026 Zhang Li <richox@apache.org>
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

//! `#if` / `#elif` expression evaluation: the constant expression subset
//! of C (integer and character constants, `defined`, `__has_include` and
//! friends, and the full operator table with C precedence).

use super::token::Tok;

/// Context the evaluator needs from the driver.
pub trait EvalCtx {
    fn is_defined(&self, name: &str) -> bool;
    fn has_include(&self, path: &str, angled: bool) -> bool;
    fn has_include_next(&self, path: &str, angled: bool) -> bool;
}

/// Evaluate `#if` tokens (already macro-expanded). Unknown identifiers
/// are 0 (C11 6.10.1p4).
pub fn eval(tokens: &[Tok], ctx: &dyn EvalCtx) -> Result<bool, String> {
    let toks: Vec<&Tok> = tokens
        .iter()
        .filter(|t| !matches!(t, Tok::Space | Tok::Newline | Tok::Splice))
        .collect();
    let mut p = Parser {
        toks: &toks,
        pos: 0,
        ctx,
        poisoned: 0,
    };
    let v = p.ternary()?;
    if p.pos != p.toks.len() {
        return Err("trailing tokens in #if expression".into());
    }
    Ok(v != 0)
}

struct Parser<'a> {
    toks: &'a [&'a Tok],
    pos: usize,
    ctx: &'a dyn EvalCtx,
    /// >0 while parsing an operand `&&`/`||`/`?:` will not evaluate
    /// (C11 6.6p4): division by zero there is not an error.
    poisoned: u32,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Tok> {
        self.toks.get(self.pos).copied()
    }

    fn eat_punct(&mut self, s: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Punct(p)) if p == s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn ternary(&mut self) -> Result<i64, String> {
        let cond = self.logical_or()?;
        if self.eat_punct("?") {
            // Only the selected arm is evaluated (C11 6.6p4); both are parsed.
            let a = if cond != 0 {
                self.ternary()?
            } else {
                self.poisoned += 1;
                let v = self.ternary();
                self.poisoned -= 1;
                v?
            };
            if !self.eat_punct(":") {
                return Err("expected ':' in #if".into());
            }
            let b = if cond != 0 {
                self.poisoned += 1;
                let v = self.ternary();
                self.poisoned -= 1;
                v?
            } else {
                self.ternary()?
            };
            Ok(if cond != 0 { a } else { b })
        } else {
            Ok(cond)
        }
    }

    fn logical_or(&mut self) -> Result<i64, String> {
        let mut l = self.logical_and()?;
        while self.eat_punct("||") {
            if l != 0 {
                self.poisoned += 1;
                let r = self.logical_and();
                self.poisoned -= 1;
                r?;
                l = 1;
            } else {
                l = (self.logical_and()? != 0) as i64;
            }
        }
        Ok(l)
    }

    fn logical_and(&mut self) -> Result<i64, String> {
        let mut l = self.bit_or()?;
        while self.eat_punct("&&") {
            if l == 0 {
                self.poisoned += 1;
                let r = self.bit_or();
                self.poisoned -= 1;
                r?;
                l = 0;
            } else {
                l = (self.bit_or()? != 0) as i64;
            }
        }
        Ok(l)
    }

    fn bit_or(&mut self) -> Result<i64, String> {
        let mut l = self.bit_xor()?;
        while self.eat_punct("|") {
            l |= self.bit_xor()?;
        }
        Ok(l)
    }

    fn bit_xor(&mut self) -> Result<i64, String> {
        let mut l = self.bit_and()?;
        while self.eat_punct("^") {
            l ^= self.bit_and()?;
        }
        Ok(l)
    }

    fn bit_and(&mut self) -> Result<i64, String> {
        let mut l = self.equality()?;
        while self.eat_punct("&") {
            l &= self.equality()?;
        }
        Ok(l)
    }

    fn equality(&mut self) -> Result<i64, String> {
        let mut l = self.relational()?;
        loop {
            if self.eat_punct("==") {
                l = (l == self.relational()?) as i64;
            } else if self.eat_punct("!=") {
                l = (l != self.relational()?) as i64;
            } else {
                return Ok(l);
            }
        }
    }

    fn relational(&mut self) -> Result<i64, String> {
        let mut l = self.shift()?;
        loop {
            if self.eat_punct("<") {
                l = (l < self.shift()?) as i64;
            } else if self.eat_punct(">") {
                l = (l > self.shift()?) as i64;
            } else if self.eat_punct("<=") {
                l = (l <= self.shift()?) as i64;
            } else if self.eat_punct(">=") {
                l = (l >= self.shift()?) as i64;
            } else {
                return Ok(l);
            }
        }
    }

    fn shift(&mut self) -> Result<i64, String> {
        let mut l = self.additive()?;
        loop {
            if self.eat_punct("<<") {
                l = l.wrapping_shl(self.additive()? as u32);
            } else if self.eat_punct(">>") {
                l = l.wrapping_shr(self.additive()? as u32);
            } else {
                return Ok(l);
            }
        }
    }

    fn additive(&mut self) -> Result<i64, String> {
        let mut l = self.multiplicative()?;
        loop {
            if self.eat_punct("+") {
                l = l.wrapping_add(self.multiplicative()?);
            } else if self.eat_punct("-") {
                l = l.wrapping_sub(self.multiplicative()?);
            } else {
                return Ok(l);
            }
        }
    }

    fn multiplicative(&mut self) -> Result<i64, String> {
        let mut l = self.unary()?;
        loop {
            if self.eat_punct("*") {
                l = l.wrapping_mul(self.unary()?);
            } else if self.eat_punct("/") {
                let r = self.unary()?;
                if r == 0 {
                    if self.poisoned > 0 {
                        l = 0;
                        continue;
                    }
                    return Err("division by zero in #if".into());
                }
                l = l.wrapping_div(r);
            } else if self.eat_punct("%") {
                let r = self.unary()?;
                if r == 0 {
                    if self.poisoned > 0 {
                        l = 0;
                        continue;
                    }
                    return Err("division by zero in #if".into());
                }
                l = l.wrapping_rem(r);
            } else {
                return Ok(l);
            }
        }
    }

    fn unary(&mut self) -> Result<i64, String> {
        if self.eat_punct("+") {
            self.unary()
        } else if self.eat_punct("-") {
            Ok(-self.unary()?)
        } else if self.eat_punct("!") {
            Ok((self.unary()? == 0) as i64)
        } else if self.eat_punct("~") {
            Ok(!self.unary()?)
        } else {
            self.primary()
        }
    }

    fn primary(&mut self) -> Result<i64, String> {
        if self.eat_punct("(") {
            let v = self.ternary()?;
            if !self.eat_punct(")") {
                return Err("expected ')' in #if".into());
            }
            return Ok(v);
        }
        match self.peek() {
            Some(Tok::Number(n)) => {
                self.pos += 1;
                parse_number(n)
            }
            Some(Tok::Char(c)) => {
                self.pos += 1;
                Ok(super::expand::char_const_value(c))
            }
            Some(Tok::Ident(name)) => {
                let name = name.clone();
                self.pos += 1;
                if name == "defined" {
                    // `defined X` or `defined(X)`
                    let paren = self.eat_punct("(");
                    let name = match self.peek() {
                        Some(Tok::Ident(n)) => {
                            let n = n.clone();
                            self.pos += 1;
                            n
                        }
                        _ => return Err("expected identifier after defined".into()),
                    };
                    if paren && !self.eat_punct(")") {
                        return Err("expected ')' after defined".into());
                    }
                    return Ok(self.ctx.is_defined(&name) as i64);
                }
                if name == "__has_include" || name == "__has_include_next" {
                    let (path, angled) = self.include_arg()?;
                    let hit = if name == "__has_include" {
                        self.ctx.has_include(&path, angled)
                    } else {
                        self.ctx.has_include_next(&path, angled)
                    };
                    return Ok(hit as i64);
                }
                if matches!(
                    name.as_str(),
                    "__has_builtin"
                        | "__has_feature"
                        | "__has_attribute"
                        | "__has_extension"
                        | "__has_c_attribute"
                        | "__has_cpp_attribute"
                        | "__has_warning"
                ) {
                    // Accept the argument and answer for the builtins this
                    // compiler actually lowers; 0 for everything else.
                    let arg = match self.peek() {
                        Some(Tok::Ident(n)) => {
                            let n = n.clone();
                            self.pos += 1;
                            n
                        }
                        _ => String::new(),
                    };
                    if self.eat_punct("(") {
                        let _ = self.ternary()?;
                        if !self.eat_punct(")") {
                            return Err("expected ')' in #if".into());
                        }
                    }
                    return Ok(super::predefine::SUPPORTED_BUILTINS.contains(&arg.as_str()) as i64);
                }
                // Unknown identifiers are 0 (C11 6.10.1p4).
                Ok(0)
            }
            other => Err(format!("unexpected token in #if: {other:?}")),
        }
    }

    /// `<foo.h>` or `"foo.h"` as a `__has_include` argument.
    fn include_arg(&mut self) -> Result<(String, bool), String> {
        if !self.eat_punct("(") {
            return Err("expected '(' after __has_include".into());
        }
        if let Some(Tok::Str(s)) = self.peek() {
            let path = s.trim_start_matches(['u', 'U', 'L']).trim_matches('"').to_string();
            self.pos += 1;
            if !self.eat_punct(")") {
                return Err("expected ')' after __has_include".into());
            }
            return Ok((path, false));
        }
        // `<` … `>` is a punctuator soup in the token stream; reassemble
        // from the raw token texts until the matching `>`.
        let mut path = String::new();
        let mut angled = false;
        loop {
            match self.peek() {
                Some(Tok::Punct(p)) if p == ")" => {
                    self.pos += 1;
                    break;
                }
                Some(Tok::Punct(p)) if p == "<" && path.is_empty() => {
                    angled = true;
                    self.pos += 1;
                }
                Some(Tok::Punct(p)) if p == ">" && angled => {
                    self.pos += 1;
                    break;
                }
                Some(t) => {
                    path.push_str(t.text());
                    self.pos += 1;
                }
                None => return Err("unterminated __has_include".into()),
            }
        }
        Ok((path, angled))
    }
}

/// Integer constant with optional suffixes (C11 6.4.4.1), wrapping.
pub fn parse_number(n: &str) -> Result<i64, String> {
    let (radix, digits) = if let Some(d) = n.strip_prefix("0x").or_else(|| n.strip_prefix("0X")) {
        (16, d)
    } else if let Some(d) = n.strip_prefix("0b").or_else(|| n.strip_prefix("0B")) {
        (2, d)
    } else if n.starts_with('0') && n.len() > 1 {
        (8, &n[1..])
    } else {
        (10, n)
    };
    let digits: String = digits
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() && *c != 'u' && *c != 'U' && *c != 'l' && *c != 'L')
        .filter(|c| *c != '\'')
        .collect();
    let digits = if digits.is_empty() { "0" } else { &digits };
    u64::from_str_radix(digits, radix)
        .map(|v| v as i64)
        .map_err(|_| format!("bad number in #if: {n}"))
}
