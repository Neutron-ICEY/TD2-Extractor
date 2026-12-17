//! Two text grammars occur in the same resources: line-oriented declarations
//! (Juice) and brace-delimited value tables. Keep one lookahead token, never
//! materialize a list of all tokens or attempt to evaluate declarations.

use crate::{
    BvError, Declaration, Document, Field, Format, MAX_DEPTH, MAX_NODES, MAX_STRING, Result, Table,
    Value,
};

#[derive(Clone, Copy, Default)]
struct Token<'a> {
    raw: &'a str,
    offset: usize,
    newline: bool,
}

impl Token<'_> {
    fn error(self, reason: &'static str) -> BvError {
        if self.raw.is_empty() {
            BvError::Truncated {
                offset: self.offset,
                needed: 1,
                remaining: 0,
            }
        } else {
            BvError::Invalid {
                offset: self.offset,
                reason,
            }
        }
    }

    fn is_atom(self) -> bool {
        !self.raw.is_empty() && !punct(self.raw.as_bytes()[0])
    }

    fn is_number(self) -> bool {
        let rest = self.raw.strip_prefix(['+', '-']).unwrap_or(self.raw);
        let digits = rest.strip_prefix('.').unwrap_or(rest);
        digits.as_bytes().first().is_some_and(u8::is_ascii_digit)
            && rest
                .bytes()
                .all(|b| b.is_ascii_digit() || b".eE+-".contains(&b))
    }

    fn atom(self) -> Result<Value> {
        let s = self.raw;
        if !self.is_atom() {
            return Err(self.error("expected a scalar"));
        }
        if s.starts_with(['"', '\'']) {
            return Ok(Value::String(unquote(s)));
        }
        if s.starts_with("F\"") || s.starts_with("F'") {
            return Ok(Value::File(unquote(&s[1..])));
        }
        let id = s
            .strip_prefix("#&")
            .or_else(|| s.strip_prefix('#'))
            .unwrap_or(s);
        if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(if s.starts_with("#&") {
                Value::UidRef(id.into())
            } else {
                Value::Uid(id.into())
            });
        }
        if s.starts_with('#') {
            return Err(self.error("expected a 32-digit identifier"));
        }
        if s.eq_ignore_ascii_case("true") {
            return Ok(Value::Bool(true));
        }
        if s.eq_ignore_ascii_case("false") {
            return Ok(Value::Bool(false));
        }
        if s.eq_ignore_ascii_case("null") {
            return Ok(Value::Null);
        }
        if self.is_number() {
            if !s.contains(['.', 'e', 'E']) {
                return s
                    .parse()
                    .map(Value::Integer)
                    .map_err(|_| self.error("invalid or overflowing integer"));
            }
            return s
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map(Value::Float)
                .ok_or_else(|| self.error("invalid or non-finite float"));
        }
        if s.parse::<f64>().is_ok_and(|n| !n.is_finite()) {
            return Err(self.error("non-finite float"));
        }
        if !s
            .chars()
            .all(|c| c.is_alphanumeric() || "_./\\-*+".contains(c))
        {
            return Err(self.error("unknown scalar syntax"));
        }
        Ok(Value::Symbol(s.into()))
    }
}

fn punct(c: u8) -> bool {
    b"{}[]<>:=,;".contains(&c)
}

// A backslash is also a path separator in unescaped game paths. In particular,
// do not translate a literal backslash followed by 'n' or 't' to a control byte.
fn unquote(s: &str) -> String {
    let quote = s.as_bytes()[0] as char;
    let mut chars = s[1..s.len() - 1].chars().peekable();
    let mut text = String::new();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(escaped) = chars.next_if(|&c| c == quote || c == '\\')
        {
            text.push(escaped);
        } else {
            text.push(c);
        }
    }
    text
}

struct Parser<'a> {
    source: &'a str,
    pos: usize,
    next: Token<'a>,
    remaining: usize,
}

impl<'a> Parser<'a> {
    fn advance(&mut self) -> Result<Token<'a>> {
        let old = self.next;
        let bytes = self.source.as_bytes();
        let before = self.pos;
        while let Some(&c) = bytes.get(self.pos) {
            let rest = &self.source[self.pos..];
            if c.is_ascii_whitespace() {
                self.pos += 1;
            } else if rest.starts_with("//") {
                self.pos += rest.find(['\n', '\r']).unwrap_or(rest.len());
            } else if let Some(body) = rest.strip_prefix("/*") {
                let n = body.find("*/").ok_or(BvError::Truncated {
                    offset: bytes.len(),
                    needed: 2,
                    remaining: 0,
                })?;
                self.pos += n + 4;
            } else {
                break;
            }
        }
        let start = self.pos;
        if let Some(&c) = bytes.get(start) {
            if punct(c) {
                self.pos += 1;
            } else if matches!(c, b'"' | b'\'')
                || (c == b'F' && matches!(bytes.get(start + 1), Some(b'"' | b'\'')))
            {
                self.pos += usize::from(c == b'F');
                let quote = bytes[self.pos];
                self.pos += 1;
                loop {
                    let Some(&byte) = bytes.get(self.pos) else {
                        return Err(BvError::Truncated {
                            offset: self.pos,
                            needed: 1,
                            remaining: 0,
                        });
                    };
                    self.pos += 1;
                    match byte {
                        end if end == quote => break,
                        b'\\' if self.pos < bytes.len() => self.pos += 1,
                        _ => {}
                    }
                }
            } else {
                while let Some(&byte) = bytes.get(self.pos) {
                    if byte.is_ascii_whitespace() || matches!(byte, b'"' | b'\'') || punct(byte) {
                        break;
                    }
                    self.pos += 1;
                }
            }
            if self.pos - start > MAX_STRING {
                return Err(BvError::Limit("token exceeds 1 MiB"));
            }
        }
        self.next = Token {
            raw: &self.source[start..self.pos],
            offset: start,
            newline: self.source[before..start].contains(['\n', '\r']),
        };
        Ok(old)
    }

    fn consume(&mut self, raw: &str) -> Result<bool> {
        if self.next.raw == raw {
            self.advance()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn expect(&mut self, raw: &str) -> Result<()> {
        if !self.consume(raw)? {
            return Err(self.next.error("unexpected token"));
        }
        Ok(())
    }

    fn count(&mut self, depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(BvError::Limit("value nesting too deep"));
        }
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or(BvError::Limit("too many values"))?;
        Ok(())
    }

    fn atom(&mut self, depth: usize) -> Result<Value> {
        self.count(depth)?;
        self.advance()?.atom()
    }

    fn value(&mut self, depth: usize) -> Result<Value> {
        if self.next.raw == "{" {
            self.table(depth)
        } else {
            let first = self.atom(depth)?;
            self.numeric_tail(first, depth)
        }
    }

    /// Numeric tuples in the table syntax are space separated. In Juice a
    /// leading integer can also be a field index, so do not infer tuples there.
    fn numeric_tail(&mut self, first: Value, depth: usize) -> Result<Value> {
        if !matches!(first, Value::Integer(_) | Value::Float(_))
            || self.next.newline
            || !self.next.is_number()
        {
            return Ok(first);
        }
        let offset = self.next.offset;
        let mut values = vec![first];
        while !self.next.newline && self.next.is_number() {
            if values.len() == 4 {
                return Err(self.next.error("too many vector components"));
            }
            values.push(self.atom(depth)?);
        }
        if values.iter().all(|v| matches!(v, Value::Integer(_))) {
            return values
                .into_iter()
                .map(|v| match v {
                    Value::Integer(n) => i32::try_from(n).map_err(|_| BvError::Invalid {
                        offset,
                        reason: "integer vector component out of range",
                    }),
                    _ => Err(BvError::Invalid {
                        offset,
                        reason: "expected integer component",
                    }),
                })
                .collect::<Result<_>>()
                .map(Value::IntegerVector);
        }
        values
            .into_iter()
            .map(|v| {
                let n = match v {
                    Value::Integer(n) => n as f32,
                    Value::Float(n) => n as f32,
                    _ => {
                        return Err(BvError::Invalid {
                            offset,
                            reason: "expected numeric component",
                        });
                    }
                };
                if n.is_finite() {
                    Ok(n)
                } else {
                    Err(BvError::Invalid {
                        offset,
                        reason: "float vector component out of range",
                    })
                }
            })
            .collect::<Result<_>>()
            .map(Value::FloatVector)
    }

    fn table(&mut self, depth: usize) -> Result<Value> {
        self.count(depth)?;
        self.expect("{")?;
        let mut t = Table::default();
        while !self.consume("}")? {
            if self.next.raw == "{" {
                t.items.push(self.table(depth + 1)?);
            } else {
                let bracket = self.consume("[")?;
                let key = self.atom(depth + 1)?;
                if bracket {
                    self.expect("]")?;
                }
                if self.consume("=")? {
                    let value = self.value(depth + 1)?;
                    t.fields.push(Field {
                        key,
                        declaration: None,
                        value,
                    });
                } else if bracket {
                    return Err(self.next.error("expected assignment after bracket key"));
                } else {
                    t.items.push(self.numeric_tail(key, depth + 1)?);
                }
            }
            self.separator()?;
        }
        Ok(Value::Table(t))
    }

    fn separator(&mut self) -> Result<()> {
        if !self.consume(",")?
            && !self.consume(";")?
            && self.next.raw != "}"
            && !self.next.newline
            && !self.next.raw.is_empty()
        {
            return Err(self.next.error("expected separator or newline"));
        }
        Ok(())
    }

    fn attributes(&mut self, depth: usize) -> Result<Vec<Field>> {
        let mut fields = Vec::new();
        while !self.consume(">")? {
            let key = self.atom(depth)?;
            self.consume("=")?;
            let value = self.atom(depth)?;
            fields.push(Field {
                key,
                declaration: None,
                value,
            });
            self.consume(",")?;
        }
        Ok(fields)
    }

    fn declarations(&mut self, depth: usize, list: bool) -> Result<Value> {
        self.count(depth)?;
        let mut table = Table::default();
        loop {
            if (depth == 0 && self.next.raw.is_empty()) || (depth != 0 && self.consume("}")?) {
                break;
            }
            let token = self.next;
            let key = self.atom(depth + 1)?;
            if !matches!(key, Value::Symbol(_)) {
                return Err(token.error("expected declaration name"));
            }
            if list && (self.next.newline || matches!(self.next.raw, "}" | ",")) {
                table.items.push(key);
            } else {
                table.fields.push(self.field(key, depth + 1, list)?);
            }
            self.separator()?;
        }
        Ok(Value::Table(table))
    }

    fn field(&mut self, key: Value, depth: usize, list: bool) -> Result<Field> {
        let mut decl = Declaration::default();
        while self.next.is_atom() && !self.next.newline {
            decl.arguments.push(self.atom(depth)?);
        }
        if self.consume("<")? {
            decl.attributes = self.attributes(depth)?;
        }
        if self.consume(":")? {
            let base = self.next;
            decl.base = Some(as_text(self.atom(depth)?, base)?);
        }
        let include = key.as_str() == Some("include");
        let explicit = self.consume("=")?;
        let mut value = if self.consume("{")? {
            if include {
                return Err(self.next.error("include cannot have a body"));
            }
            self.declarations(depth, matches!(key.as_str(), Some("enum" | "list")))?
        } else if include {
            if decl.arguments.len() != 1
                || explicit
                || !decl.attributes.is_empty()
                || decl.base.is_some()
            {
                return Err(self.next.error("expected one include path"));
            }
            decl.arguments
                .pop()
                .ok_or_else(|| self.next.error("missing include path"))?
        } else if depth == 1 || decl.base.is_some() {
            return Err(self.next.error("expected declaration body"));
        } else if explicit {
            self.atom(depth)?
        } else if list && decl.arguments.is_empty() && !decl.attributes.is_empty() {
            Value::Unassigned
        } else {
            decl.arguments
                .pop()
                .ok_or_else(|| self.next.error("missing field value"))?
        };
        if include || key.as_str() == Some("file") {
            value = Value::File(as_text(value, self.next)?);
        }
        let declaration = (decl != Declaration::default()).then(|| Box::new(decl));
        Ok(Field {
            key,
            declaration,
            value,
        })
    }
}

fn as_text(value: Value, token: Token<'_>) -> Result<String> {
    match value {
        Value::String(s) | Value::File(s) | Value::Symbol(s) => Ok(s),
        _ => Err(token.error("expected a name or path")),
    }
}

pub(super) fn parse(bytes: &[u8]) -> Result<Document> {
    let source = std::str::from_utf8(bytes).map_err(|e| BvError::Unsupported {
        offset: e.valid_up_to(),
        reason: "not a UTF-8 document",
    })?;
    if let Some(offset) = bytes
        .iter()
        .position(|&b| b != 0 && b < 0x20 && !b.is_ascii_whitespace())
    {
        return Err(BvError::Unsupported {
            offset,
            reason: "embedded control byte",
        });
    }
    let mut parser = Parser {
        source,
        pos: usize::from(source.starts_with('\u{feff}')) * 3,
        next: Token::default(),
        remaining: MAX_NODES,
    };
    // Layer resources carry a table header, a NUL, then one or more
    // adjacent tables. Validate every section with a shared node budget.
    let root = if let Some((header, body)) = source.split_once('\0') {
        if let Some(extra) = body.find('\0') {
            return Err(BvError::Unsupported {
                offset: header.len() + 1 + extra,
                reason: "unexpected NUL in section",
            });
        }
        parser.count(0)?;
        parser.source = header;
        parser.advance()?;
        let mut sections = vec![parser.table(1)?];
        if !parser.next.raw.is_empty() {
            return Err(parser.next.error("trailing section header data"));
        }
        parser.source = source;
        parser.pos = header.len() + 1;
        parser.advance()?;
        loop {
            sections.push(parser.table(1)?);
            if parser.next.raw.is_empty() {
                break;
            }
        }
        Value::Sections(sections)
    } else {
        parser.advance()?;
        match parser.next.raw {
            "" => {
                return Err(BvError::Unsupported {
                    offset: 0,
                    reason: "no declaration or table",
                });
            }
            "{" => parser.table(0)?,
            _ => parser.declarations(0, false)?,
        }
    };
    if !parser.next.raw.is_empty() {
        return Err(parser.next.error("trailing data"));
    }
    Ok(Document {
        format: Format::Juice,
        root,
        binary: None,
        source: Some(source.to_owned()),
    })
}
