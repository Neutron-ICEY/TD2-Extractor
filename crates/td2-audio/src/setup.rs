//! Restore a Vorbis I setup packet from compact fields. Untrusted streams can
//! select only public codebooks. Check the floor, residue and mapping indices
//! and the total expanded vector budget before invoking the codec.

use super::AudioError::{self as Error, Invalid, Limit, Truncated, UnsupportedCodec};

#[path = "books.rs"]
mod books;

struct Book {
    dimensions: u32,
    lengths: &'static [u8],
    lookup: Option<Lookup>,
}

struct Lookup {
    minimum: i32,
    delta: i32,
    width: u32,
    values: &'static [u8],
}

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    used: u32,
}

impl Bits {
    // Fields in Vorbis are packed least significant bit first.
    fn put(&mut self, mut value: u32, mut width: u32) {
        while width > 0 {
            if self.used == 0 {
                self.bytes.push(0);
            }
            let n = width.min(8 - self.used);
            let i = self.bytes.len() - 1;
            self.bytes[i] |= ((value & ((1 << n) - 1)) << self.used) as u8;
            self.used = (self.used + n) & 7;
            width -= n;
            value >>= n;
        }
    }

    fn book(&mut self, book: &Book) {
        self.put(0x564342, 24);
        self.put(book.dimensions, 16);
        self.put(book.lengths.len() as u32, 24);
        self.put(0, 1); // unordered
        let sparse = book.lengths.contains(&0);
        self.put(sparse as u32, 1);
        for &length in book.lengths {
            if sparse {
                self.put((length != 0) as u32, 1);
            }
            if length > 0 {
                self.put(u32::from(length - 1), 5);
            }
        }
        if let Some(q) = &book.lookup {
            self.put(1, 4); // implicit lookup, no sequence accumulation
            self.put(q.minimum as u32, 32);
            self.put(q.delta as u32, 32);
            self.put(q.width - 1, 4);
            self.put(0, 1);
            for &value in q.values {
                self.put(u32::from(value), q.width);
            }
        } else {
            self.put(0, 4);
        }
    }
}

pub(super) struct Setup {
    books: Vec<&'static Book>,
    tail: Bits,
}

impl Setup {
    pub fn packet(&self) -> Vec<u8> {
        let mut packet = Bits {
            bytes: b"\x05vorbis".to_vec(),
            used: 0,
        };
        packet.put((self.books.len() - 1) as u32, 8);
        for book in &self.books {
            packet.book(book);
        }
        for &byte in &self.tail.bytes {
            packet.put(u32::from(byte), 8);
        }
        packet.bytes
    }
}

struct Parser<'a> {
    input: &'a [u8],
    cursor: usize,
    setup: Setup,
}

fn unsupported() -> Error {
    UnsupportedCodec("vorbis_variant".into())
}

impl Parser<'_> {
    fn read(&mut self, width: u32) -> Result<u32, Error> {
        let mut value = 0;
        for i in 0..width {
            let byte = self
                .input
                .get(self.cursor / 8)
                .ok_or(Truncated("Vorbis setup"))?;
            value |= u32::from((byte >> (self.cursor % 8)) & 1) << i;
            self.cursor += 1;
        }
        Ok(value)
    }

    fn copy(&mut self, width: u32) -> Result<u32, Error> {
        let value = self.read(width)?;
        self.setup.tail.put(value, width);
        Ok(value)
    }

    fn book(&self, id: u32) -> Result<&'static Book, Error> {
        self.setup
            .books
            .get(id as usize)
            .copied()
            .ok_or(Invalid("Vorbis codebook index"))
    }

    fn floor_book(&self, id: u32) -> Result<(), Error> {
        let book = self.book(id)?;
        if book.lookup.is_some() || book.dimensions != 1 {
            return Err(Invalid("Vorbis floor codebook"));
        }
        Ok(())
    }

    fn floor(&mut self, exponent: u8) -> Result<(), Error> {
        self.setup.tail.put(1, 16); // floor type 1
        let count = self.copy(5)? as usize;
        let mut classes = [0; 31];
        let mut dimensions = [0; 16];
        let mut class_count = 0;
        for class in &mut classes[..count] {
            *class = self.copy(4)? as usize;
            class_count = class_count.max(*class + 1);
        }
        for dimension in &mut dimensions[..class_count] {
            *dimension = self.copy(3)? + 1;
            let subclass = self.copy(2)?;
            if subclass > 0 {
                let id = self.copy(8)?;
                self.floor_book(id)?;
            }
            for _ in 0..1 << subclass {
                let id = self.copy(8)?;
                if id != 0 {
                    self.floor_book(id - 1)?;
                }
            }
        }
        self.copy(2)?; // multiplier
        let range = self.copy(4)?;
        if range + 1 != u32::from(exponent) {
            return Err(unsupported());
        }
        let mut positions = vec![0];
        for &class in &classes[..count] {
            for _ in 0..dimensions[class] {
                let x = self.copy(range)?;
                if positions.len() >= 64 || positions.contains(&x) {
                    return Err(Invalid("Vorbis floor points"));
                }
                positions.push(x);
            }
        }
        Ok(())
    }

    fn residue(&mut self, exponent: u8, channels: u8) -> Result<(), Error> {
        let kind = self.read(2)?;
        if !matches!(kind, 1 | 2) || (kind == 2 && channels != 2) {
            return Err(unsupported());
        }
        self.setup.tail.put(kind, 16);
        let begin = self.copy(24)?;
        let end = self.copy(24)?;
        let partition = self.copy(24)? + 1;
        let span = if kind == 2 {
            1 << exponent
        } else {
            1 << (exponent - 1)
        };
        if begin >= end || end > span || partition > end - begin || (end - begin) % partition != 0 {
            return Err(Invalid("Vorbis residue bounds"));
        }
        let classes = self.copy(6)? + 1;
        let id = self.copy(8)?;
        let book = self.book(id)?;
        if book.lookup.is_some()
            || book.dimensions != 2
            || book.lengths.len() != (classes * classes) as usize
        {
            return Err(Invalid("Vorbis residue class book"));
        }
        let mut count = 0;
        for _ in 0..classes {
            count += self.copy(3)?.count_ones();
            if self.copy(1)? != 0 {
                count += self.copy(5)?.count_ones();
            }
        }
        for _ in 0..count {
            let id = self.copy(8)?;
            let book = self.book(id)?;
            if book.lookup.is_none() || partition % book.dimensions != 0 {
                return Err(Invalid("Vorbis residue vector book"));
            }
        }
        Ok(())
    }

    fn mapping(&mut self, mode: u32, channels: u8) -> Result<(), Error> {
        self.setup.tail.put(0, 16);
        if self.copy(1)? != 0 {
            return Err(unsupported()); // multiple submaps
        }
        if self.copy(1)? != 0
            && (channels != 2 || self.copy(8)? != 0 || self.copy(1)? != 0 || self.copy(1)? != 1)
        {
            return Err(unsupported());
        }
        if self.copy(2)? != 0
            || self.copy(8)? != 0
            || self.copy(8)? != mode
            || self.copy(8)? != mode
        {
            return Err(Invalid("Vorbis mapping"));
        }
        Ok(())
    }

    fn pair(&mut self) -> Result<(), Error> {
        if self.copy(6)? != 1 {
            return Err(unsupported());
        }
        Ok(())
    }
}

pub(super) fn parse(input: &[u8], channels: u8, blocks: [u8; 2]) -> Result<Setup, Error> {
    let mut parser = Parser {
        input,
        cursor: 0,
        setup: Setup {
            books: Vec::new(),
            tail: Bits::default(),
        },
    };
    let count = parser.read(8)? + 1;
    let mut components = 0;
    for _ in 0..count {
        let id = parser.read(10)?;
        let book = books::BOOKS.get(id as usize).ok_or_else(unsupported)?;
        components += book.lengths.len() * book.dimensions as usize;
        if components > 131_072 {
            return Err(Limit("expanded Vorbis codebooks"));
        }
        parser.setup.books.push(book);
    }
    parser.setup.tail.put(0, 22); // one time-domain transform of type 0
    parser.pair()?;
    for exponent in blocks {
        parser.floor(exponent)?;
    }
    parser.pair()?;
    for exponent in blocks {
        parser.residue(exponent, channels)?;
    }
    parser.pair()?;
    for mode in 0..=1 {
        parser.mapping(mode, channels)?;
    }
    parser.pair()?;
    for mode in 0..=1 {
        if parser.copy(1)? != mode {
            return Err(unsupported());
        }
        parser.setup.tail.put(0, 32); // window and transform type 0
        if parser.copy(8)? != mode {
            return Err(Invalid("Vorbis mode mapping"));
        }
    }
    parser.setup.tail.put(1, 1); // framing bit
    let remaining = input.len() * 8 - parser.cursor;
    if remaining > 7 || parser.read(remaining as u32)? != 0 {
        return Err(Invalid("Vorbis setup padding"));
    }
    Ok(parser.setup)
}
