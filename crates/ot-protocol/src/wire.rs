//! Little-endian readers and writers for packet bodies.

use crate::game::Dialect;
use ot_game::Position;

#[derive(Debug, thiserror::Error, PartialEq, Eq, Clone)]
pub enum WireError {
    #[error("packet ended early: needed {needed} more byte(s) at offset {offset}")]
    UnexpectedEnd { offset: usize, needed: usize },
    #[error("unknown opcode 0x{opcode:02X} at offset {offset}")]
    UnknownOpcode { opcode: u8, offset: usize },
    #[error("{0}")]
    Invalid(&'static str),
}

pub type WireResult<T> = Result<T, WireError>;

#[derive(Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    dialect: Dialect,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, dialect: Dialect::default() }
    }

    /// The same bytes, from a server that writes this way.
    #[must_use]
    pub fn of(self, dialect: Dialect) -> Self {
        Self { dialect, ..self }
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    pub fn offset(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    pub fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    pub fn bytes(&mut self, n: usize) -> WireResult<&'a [u8]> {
        if self.remaining() < n {
            return Err(WireError::UnexpectedEnd { offset: self.pos, needed: n - self.remaining() });
        }
        let out = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    pub fn skip(&mut self, n: usize) -> WireResult<()> {
        self.bytes(n).map(|_| ())
    }

    pub fn rest(&mut self) -> &'a [u8] {
        let out = &self.data[self.pos..];
        self.pos = self.data.len();
        out
    }

    pub fn u8(&mut self) -> WireResult<u8> {
        Ok(self.bytes(1)?[0])
    }

    pub fn u16(&mut self) -> WireResult<u16> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }

    pub fn u32(&mut self) -> WireResult<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    pub fn u64(&mut self) -> WireResult<u64> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }

    pub fn peek_u16(&self) -> WireResult<u16> {
        if self.remaining() < 2 {
            return Err(WireError::UnexpectedEnd { offset: self.pos, needed: 2 - self.remaining() });
        }
        Ok(u16::from_le_bytes([self.data[self.pos], self.data[self.pos + 1]]))
    }

    /// Strings are Latin-1 on the wire; each byte maps to the same code point.
    pub fn string(&mut self) -> WireResult<String> {
        let len = usize::from(self.u16()?);
        Ok(self.bytes(len)?.iter().map(|&b| char::from(b)).collect())
    }

    pub fn position(&mut self) -> WireResult<Position> {
        Ok(Position { x: self.u16()?, y: self.u16()?, z: self.u8()? })
    }
}

#[derive(Default, Clone, Debug)]
pub struct Writer {
    buf: Vec<u8>,
    dialect: Dialect,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    /// For a server that reads this way, or a test that plays one.
    #[must_use]
    pub fn of(self, dialect: Dialect) -> Self {
        Self { dialect, ..self }
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }

    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    pub fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(v);
        self
    }

    /// Writes Latin-1; characters outside it become `?`. Longer than 65535 bytes is truncated.
    pub fn string(&mut self, v: &str) -> &mut Self {
        let bytes: Vec<u8> = v.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?')).take(0xFFFF).collect();
        self.u16(bytes.len() as u16);
        self.buf.extend_from_slice(&bytes);
        self
    }

    pub fn position(&mut self, p: Position) -> &mut Self {
        self.u16(p.x).u16(p.y).u8(p.z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut w = Writer::new();
        w.u8(7).u16(0xBEEF).u32(0xDEAD_BEEF).string("Olá").position(Position { x: 1000, y: 2000, z: 7 });
        let bytes = w.into_bytes();
        let mut r = Reader::new(&bytes);
        assert_eq!(r.u8().unwrap(), 7);
        assert_eq!(r.peek_u16().unwrap(), 0xBEEF);
        assert_eq!(r.u16().unwrap(), 0xBEEF);
        assert_eq!(r.u32().unwrap(), 0xDEAD_BEEF);
        assert_eq!(r.string().unwrap(), "Olá");
        assert_eq!(r.position().unwrap(), Position { x: 1000, y: 2000, z: 7 });
        assert!(r.is_empty());
        assert_eq!(r.u8(), Err(WireError::UnexpectedEnd { offset: bytes.len(), needed: 1 }));
    }

    #[test]
    fn string_that_overruns_is_an_error() {
        let mut r = Reader::new(&[5, 0, b'a']);
        assert!(matches!(r.string(), Err(WireError::UnexpectedEnd { .. })));
    }
}
