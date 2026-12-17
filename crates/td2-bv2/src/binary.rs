use crate::{
    BinaryTables, BvError, Document, Field, Format, MAX_DEPTH, MAX_INPUT_BYTES, MAX_NODES,
    MAX_STRING, Result, Symbol, Table, Value,
};

const MAX_WORDS: usize = 2_097_152;
const MAX_SLOTS: usize = 262_144;
const MAX_SYMBOLS: usize = 262_144;

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    format: Format,
}

impl<'a> Reader<'a> {
    fn invalid(&self, reason: &'static str) -> BvError {
        BvError::Invalid {
            offset: self.pos,
            reason,
        }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let rest = &self.bytes[self.pos..];
        let result = rest.get(..n).ok_or(BvError::Truncated {
            offset: self.pos,
            needed: n,
            remaining: rest.len(),
        })?;
        self.pos += n;
        Ok(result)
    }

    fn number(&mut self) -> Result<u32> {
        let first = u32::from(self.take(1)?[0]);
        let low = self.format == Format::Bv2;
        let width = if low { first & 3 } else { first >> 6 };
        let bits = if low { first >> 2 } else { first & 63 };
        match width {
            0 => Ok(bits),
            1 => Ok(bits | (u32::from(self.take(1)?[0]) << 6)),
            2 => {
                let end = self.take(3)?;
                Ok(bits | (u32::from_le_bytes([end[0], end[1], end[2], 0]) << 6))
            }
            _ if bits != 0 => Err(self.invalid("unknown full word prefix")),
            _ => {
                let full = self.take(4)?;
                Ok(u32::from_le_bytes([full[0], full[1], full[2], full[3]]))
            }
        }
    }

    // Metadata uses unsigned 6/14/30/32-bit payloads. A value word uses
    // the same envelope with a signed payload, even for UID limbs and
    // packed scalars. Extend before interpreting the low tag bits.
    fn word(&mut self) -> Result<(u32, u8)> {
        let start = self.pos;
        let bits = self.number()?;
        let width = match self.pos - start {
            1 => 6,
            2 => 14,
            4 => 30,
            _ => 32,
        };
        let shift = 32 - width;
        let signed = ((bits << shift) as i32) >> shift;
        Ok((signed as u32, width))
    }

    fn count(&mut self, max: usize, context: &'static str) -> Result<usize> {
        let count = self.number()? as usize;
        if count > max {
            return Err(BvError::Limit(context));
        }
        Ok(count)
    }

    fn symbols(&mut self, n: usize) -> Result<Vec<Symbol>> {
        let mut lengths = Vec::new();
        for _ in 0..n {
            let code = self.number()?;
            let len = (code >> 1) as usize;
            if len > MAX_STRING {
                return Err(BvError::Limit("string exceeds 1 MiB"));
            }
            lengths.push((len, code & 1 != 0));
        }
        let mut result = Vec::with_capacity(n);
        for (len, flagged) in lengths {
            let offset = self.pos;
            let text = self.take(len + 1)?;
            if text[len] != 0 {
                return Err(BvError::Invalid {
                    offset: offset + len,
                    reason: "missing string terminator",
                });
            }
            let text = std::str::from_utf8(&text[..len]).map_err(|e| BvError::Invalid {
                offset: offset + e.valid_up_to(),
                reason: "invalid UTF-8 in string table",
            })?;
            result.push(Symbol {
                text: text.to_owned(),
                flagged,
            });
        }
        Ok(result)
    }
}

pub(super) fn parse(bytes: &[u8]) -> Result<Document> {
    let mut input = Reader {
        bytes,
        pos: 0,
        format: Format::Bv2,
    };
    let format = match input.take(4)? {
        b"\xffBV2" => Format::Bv2,
        b"\xffBVM" => Format::Bvm,
        _ => {
            return Err(BvError::Unsupported {
                offset: 0,
                reason: "unknown magic",
            });
        }
    };
    input.format = format;
    let version = input.number()?;
    if version != 4 {
        return Err(BvError::Unsupported {
            offset: 4,
            reason: "expected version 4",
        });
    }
    let nstrings = input.count(MAX_SYMBOLS, "too many strings")?;
    let nslots = input.count(MAX_SLOTS, "too many slots")?;
    let flagged_slots = input.number()?;
    if flagged_slots as usize > nslots {
        return Err(input.invalid("flagged count exceeds slot count"));
    }
    let nwords = input.count(MAX_WORDS, "too many value words")?;
    let root_offset = input.pos;
    let (root_code, root_width) = input.word()?;
    let strings = input.symbols(nstrings)?;
    let mut words = Vec::new();
    let mut offsets = Vec::new();
    let mut word_widths = Vec::new();
    for _ in 0..nwords {
        offsets.push(input.pos);
        let (word, width) = input.word()?;
        words.push(word);
        word_widths.push(width);
    }
    let mut tags = Vec::new();
    let mut slots = Vec::new();
    let mut start = 0;
    for _ in 0..nslots {
        let offset = input.pos;
        let tag = input.number()?;
        tags.push(tag);
        // The word stream is followed by all slot tags. Partition it before
        // following any references, including slots the root never reaches.
        let tail = &words[start..];
        let width = match tag & !1 {
            0 => {
                if tail.len() < 2 {
                    return Err(input.invalid("missing table counts"));
                }
                let size = 2 + u64::from(tail[0]) + 2 * u64::from(tail[1]);
                if size > tail.len() as u64 {
                    return Err(input.invalid("table exceeds word stream"));
                }
                for (j, &word) in tail[2..size as usize].iter().enumerate() {
                    validate_code(word, slots.len(), strings.len(), offsets[start + 2 + j])?;
                }
                size as usize
            }
            2 => 1,
            4 | 18 | 20 => 2,
            14 | 16 => 3,
            10 | 12 | 22 | 24 => 4,
            _ => return Err(BvError::Slot { offset, tag }),
        };
        if width > tail.len() {
            return Err(input.invalid("slot exceeds word stream"));
        }
        if matches!(tag & !1, 10 | 14 | 18) {
            for (i, &bits) in tail[..width].iter().enumerate() {
                if !f32::from_bits(bits).is_finite() {
                    return Err(BvError::Invalid {
                        offset: offsets[start + i],
                        reason: "non-finite vector component",
                    });
                }
            }
        }
        slots.push(Slot {
            tag,
            words: &tail[..width],
            offset,
        });
        start += width;
    }
    if start != nwords || input.pos != bytes.len() {
        return Err(input.invalid("unclaimed words or trailing bytes"));
    }
    if tags.iter().filter(|&&t| t & 1 == 1).count() != flagged_slots as usize {
        return Err(input.invalid("flagged slot count mismatch"));
    }
    validate_code(root_code, nslots, nstrings, root_offset)?;
    let root = Tree {
        strings: &strings,
        slots: &slots,
        remaining_nodes: MAX_NODES,
        remaining_text: MAX_INPUT_BYTES,
    }
    .value(root_code, 0)?;
    Ok(Document {
        format,
        root,
        binary: Some(BinaryTables {
            version,
            root_code,
            root_width,
            flagged_slots,
            strings,
            words,
            word_widths,
            tags,
        }),
        source: None,
    })
}

// 3, 7 and 11 are inline null/true/false. Other codes ending in 11
// reference earlier slots. Requiring a strict predecessor excludes cycles.
fn validate_code(word: u32, slots: usize, strings: usize, offset: usize) -> Result<()> {
    match word & 3 {
        2 if (word >> 3) as usize >= strings => Err(BvError::Invalid {
            offset,
            reason: "string index out of bounds",
        }),
        3 if (word >> 2) as usize >= slots + 3 => Err(BvError::Invalid {
            offset,
            reason: "slot index out of bounds or forward reference",
        }),
        _ => Ok(()),
    }
}

#[derive(Clone, Copy)]
struct Slot<'a> {
    tag: u32,
    words: &'a [u32],
    offset: usize,
}

struct Tree<'a> {
    strings: &'a [Symbol],
    slots: &'a [Slot<'a>],
    remaining_nodes: usize,
    remaining_text: usize,
}

impl Tree<'_> {
    fn value(&mut self, word: u32, depth: usize) -> Result<Value> {
        if depth > MAX_DEPTH {
            return Err(BvError::Limit("value nesting too deep"));
        }
        self.remaining_nodes = self
            .remaining_nodes
            .checked_sub(1)
            .ok_or(BvError::Limit("too many expanded values"))?;
        Ok(match word & 3 {
            0 => Value::Integer(i64::from((word as i32) >> 2)),
            // Inline floats pack a sign, a six-bit exponent and all 23
            // fraction bits above the two tag bits. The exponent spans
            // biased f32 exponents 96..=159. Vector words are ordinary f32.
            1 => {
                let sign = word & 0x8000_0000;
                let magnitude = ((word & 0x7fff_ffff) >> 2) + (96 << 23);
                Value::Float(f64::from(f32::from_bits(sign | magnitude)))
            }
            2 => {
                let entry = &self.strings[(word >> 3) as usize];
                self.remaining_text = self
                    .remaining_text
                    .checked_sub(entry.text.len())
                    .ok_or(BvError::Limit("expanded strings exceed 32 MiB"))?;
                if word & 4 != 0 {
                    Value::File(entry.text.clone())
                } else if entry.flagged {
                    Value::Symbol(entry.text.clone())
                } else {
                    Value::String(entry.text.clone())
                }
            }
            _ => match word >> 2 {
                0 => Value::Null,
                1 => Value::Bool(true),
                2 => Value::Bool(false),
                n => self.slot(self.slots[n as usize - 3], depth)?,
            },
        })
    }

    fn slot(&mut self, slot: Slot<'_>, depth: usize) -> Result<Value> {
        let Slot { tag, words, offset } = slot;
        Ok(match tag & !1 {
            0 => {
                let (items, rest) = words[2..].split_at(words[0] as usize);
                let (keys, values) = rest.split_at(words[1] as usize);
                let mut table = Table::default();
                for &code in items {
                    table.items.push(self.value(code, depth + 1)?);
                }
                for (&key, &value) in keys.iter().zip(values) {
                    table.fields.push(Field {
                        key: self.value(key, depth + 1)?,
                        declaration: None,
                        value: self.value(value, depth + 1)?,
                    });
                }
                Value::Table(table)
            }
            2 => Value::Bits32(format!("{:08X}", words[0])),
            4 => Value::Bits64(format!("{:08X}{:08X}", words[1], words[0])),
            10 | 14 | 18 => Value::FloatVector(words.iter().copied().map(f32::from_bits).collect()),
            12 | 16 | 20 => Value::IntegerVector(words.iter().map(|&w| w as i32).collect()),
            22 | 24 => {
                let id = format!(
                    "{:08X}{:08X}{:08X}{:08X}",
                    words[1], words[0], words[3], words[2]
                );
                if tag & !1 == 22 {
                    Value::Uid(id)
                } else {
                    Value::Uid24(id)
                }
            }
            _ => return Err(BvError::Slot { offset, tag }),
        })
    }
}
