//! Frames: `[u16 length][u32 adler32][body]`, where the body is XTEA-encrypted
//! `[u16 inner length][payload][padding]` once both sides have the session key.
//! Symmetric, so a server can use it too.

use crate::adler::adler32;
use crate::xtea::{self, XteaKey};

#[derive(Debug, thiserror::Error, PartialEq, Eq, Clone)]
pub enum FrameError {
    #[error("frame is too short")]
    TooShort,
    #[error("checksum mismatch")]
    Checksum,
    #[error("encrypted body is not a multiple of 8 bytes")]
    Alignment,
    #[error("inner length {inner} exceeds the body ({body} bytes)")]
    InnerLength { inner: usize, body: usize },
    #[error("payload of {0} bytes does not fit in a frame")]
    TooLong(usize),
}

/// TFS closes a connection whose frame length field is this or more.
pub const FRAME_LENGTH_LIMIT: usize = 65500 - 16;
/// Largest payload whose encrypted frame stays under `FRAME_LENGTH_LIMIT`.
pub const MAX_PAYLOAD: usize = (FRAME_LENGTH_LIMIT - 1 - 4) / 8 * 8 - 2;

/// Frames a payload without encryption (the first packet a client sends).
pub fn seal_plain(payload: &[u8]) -> Result<Vec<u8>, FrameError> {
    if payload.len() + 4 >= FRAME_LENGTH_LIMIT {
        return Err(FrameError::TooLong(payload.len()));
    }
    let mut out = Vec::with_capacity(payload.len() + 6);
    out.extend_from_slice(&((payload.len() + 4) as u16).to_le_bytes());
    out.extend_from_slice(&adler32(payload).to_le_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

/// Frames and encrypts a payload.
pub fn seal(payload: &[u8], key: &XteaKey) -> Result<Vec<u8>, FrameError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(FrameError::TooLong(payload.len()));
    }
    let mut body = Vec::with_capacity(payload.len() + 10);
    body.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    body.extend_from_slice(payload);
    body.resize(body.len().next_multiple_of(8), 0x33);
    xtea::encrypt(&mut body, key);
    seal_plain(&body)
}

/// Checks the checksum of a frame body (everything after the u16 length) and returns what follows it.
pub fn open_plain(frame: &[u8]) -> Result<&[u8], FrameError> {
    if frame.len() < 4 {
        return Err(FrameError::TooShort);
    }
    let (sum, body) = frame.split_at(4);
    if u32::from_le_bytes(sum.try_into().unwrap()) != adler32(body) {
        return Err(FrameError::Checksum);
    }
    Ok(body)
}

/// Checks, decrypts and unwraps a frame body (everything after the u16 length).
pub fn open(frame: &[u8], key: &XteaKey) -> Result<Vec<u8>, FrameError> {
    let mut body = open_plain(frame)?.to_vec();
    if body.is_empty() || body.len() % 8 != 0 {
        return Err(FrameError::Alignment);
    }
    xtea::decrypt(&mut body, key);
    let inner = usize::from(u16::from_le_bytes([body[0], body[1]]));
    if inner + 2 > body.len() {
        return Err(FrameError::InnerLength { inner, body: body.len() });
    }
    body.truncate(inner + 2);
    body.drain(..2);
    Ok(body)
}

/// Splits a byte stream into frame bodies.
#[derive(Default)]
pub struct FrameBuffer {
    buf: Vec<u8>,
}

impl FrameBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn extend(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The next complete frame body (without its u16 length), if one has arrived.
    pub fn next_frame(&mut self) -> Option<Vec<u8>> {
        if self.buf.len() < 2 {
            return None;
        }
        let len = usize::from(u16::from_le_bytes([self.buf[0], self.buf[1]]));
        if self.buf.len() < 2 + len {
            return None;
        }
        let frame = self.buf[2..2 + len].to_vec();
        self.buf.drain(..2 + len);
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: XteaKey = [11, 22, 33, 44];

    #[test]
    fn encrypted_round_trip_for_every_padding() {
        for len in 0..40 {
            let payload: Vec<u8> = (0..len as u8).collect();
            let wire = seal(&payload, &KEY).unwrap();
            assert_eq!((wire.len() - 6) % 8, 0);
            let mut buffer = FrameBuffer::new();
            buffer.extend(&wire);
            let frame = buffer.next_frame().unwrap();
            assert_eq!(open(&frame, &KEY).unwrap(), payload);
            assert!(buffer.next_frame().is_none());
        }
    }

    #[test]
    fn frames_split_across_reads() {
        let a = seal(b"first", &KEY).unwrap();
        let b = seal_plain(b"second").unwrap();
        let stream = [a, b].concat();
        let mut buffer = FrameBuffer::new();
        let mut frames = Vec::new();
        for byte in stream {
            buffer.extend(&[byte]);
            while let Some(frame) = buffer.next_frame() {
                frames.push(frame);
            }
        }
        assert_eq!(frames.len(), 2);
        assert_eq!(open(&frames[0], &KEY).unwrap(), b"first");
        assert_eq!(open_plain(&frames[1]).unwrap(), b"second");
    }

    #[test]
    fn damage_is_detected() {
        let mut wire = seal(b"payload", &KEY).unwrap();
        let last = wire.len() - 1;
        wire[last] ^= 1;
        assert_eq!(open(&wire[2..], &KEY), Err(FrameError::Checksum));
        assert_eq!(open_plain(&[1, 2]), Err(FrameError::TooShort));
        // A wrong key gives garbage; the inner length check catches most of it.
        let wire = seal(&[0u8; 3], &KEY).unwrap();
        assert!(open(&wire[2..], &[9, 9, 9, 9]).map(|p| p != [0u8; 3]).unwrap_or(true));
        assert_eq!(seal(&vec![0; MAX_PAYLOAD + 1], &KEY), Err(FrameError::TooLong(MAX_PAYLOAD + 1)));
        let largest = seal(&vec![0; MAX_PAYLOAD], &KEY).unwrap();
        assert!(usize::from(u16::from_le_bytes([largest[0], largest[1]])) < FRAME_LENGTH_LIMIT);
    }
}
