//! The binary node tree that `items.otb` and `.otbm` maps share: a 4-byte identifier,
//! then nested nodes. `0xFE` starts a node, `0xFF` ends it, `0xFD` escapes the next byte.

use crate::DataError;

const NODE_START: u8 = 0xFE;
const NODE_END: u8 = 0xFF;
const ESCAPE: u8 = 0xFD;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub kind: u8,
    /// The node's own data, with escapes removed.
    pub props: Vec<u8>,
    pub children: Vec<Node>,
}

/// Parses a whole file and returns its root node.
pub fn parse(bytes: &[u8]) -> Result<Node, DataError> {
    if bytes.len() < 5 || bytes[4] != NODE_START {
        return Err(DataError::format("not a node tree file"));
    }
    let mut pos = 5;
    let root = parse_node(bytes, &mut pos, 0)?;
    Ok(root)
}

fn parse_node(bytes: &[u8], pos: &mut usize, depth: usize) -> Result<Node, DataError> {
    if depth > 32 {
        return Err(DataError::format("node tree is nested too deeply"));
    }
    let end = || DataError::format("node tree ends in the middle of a node");
    let kind = *bytes.get(*pos).ok_or_else(end)?;
    *pos += 1;
    let mut node = Node { kind, props: Vec::new(), children: Vec::new() };
    loop {
        let byte = *bytes.get(*pos).ok_or_else(end)?;
        *pos += 1;
        match byte {
            NODE_START => node.children.push(parse_node(bytes, pos, depth + 1)?),
            NODE_END => return Ok(node),
            ESCAPE => {
                node.props.push(*bytes.get(*pos).ok_or_else(end)?);
                *pos += 1;
            }
            // Data after the first child would be ambiguous; the format never writes it.
            _ if !node.children.is_empty() => return Err(DataError::format("node data after a child node")),
            other => node.props.push(other),
        }
    }
}

/// Walks through a node tree file without building the tree: a large map has millions
/// of nodes, and nobody needs more than one at a time.
///
/// ```ignore
/// let (kind, mut inside) = walk.enter(&mut data)?;
/// while inside {
///     let (kind, deeper) = walk.enter(&mut data)?; // a node inside the first
///     walk.leave(deeper)?;                         // past whatever that one holds
///     inside = walk.another()?;
/// }
/// ```
pub struct Walk<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Walk<'a> {
    /// Stands before the root node.
    pub fn new(bytes: &'a [u8]) -> Result<Self, DataError> {
        if bytes.len() < 5 || bytes[4] != NODE_START {
            return Err(DataError::format("not a node tree file"));
        }
        Ok(Self { bytes, pos: 5 })
    }

    fn byte(&mut self) -> Result<u8, DataError> {
        let byte = self.bytes.get(self.pos).ok_or_else(|| DataError::format("node tree ends in the middle of a node"));
        self.pos += 1;
        byte.copied()
    }

    /// Goes into the node that starts here and puts its own data into `data`, with
    /// escapes removed. Returns its kind, and whether a node starts inside it; if not,
    /// it has ended.
    pub fn enter(&mut self, data: &mut Vec<u8>) -> Result<(u8, bool), DataError> {
        data.clear();
        let kind = self.byte()?;
        loop {
            match self.byte()? {
                NODE_START => return Ok((kind, true)),
                NODE_END => return Ok((kind, false)),
                ESCAPE => data.push(self.byte()?),
                other => data.push(other),
            }
        }
    }

    /// After a node has ended: whether another one starts next to it. If not, the node
    /// around them has ended.
    pub fn another(&mut self) -> Result<bool, DataError> {
        match self.byte()? {
            NODE_START => Ok(true),
            NODE_END => Ok(false),
            _ => Err(DataError::format("node data after a child node")),
        }
    }

    /// Goes past the rest of the node last entered; `inside` is what `enter` or
    /// `another` said last.
    pub fn leave(&mut self, inside: bool) -> Result<(), DataError> {
        // The node inside, and the one around it.
        let mut open = if inside { 2 } else { 0 };
        while open > 0 {
            match self.byte()? {
                NODE_START => open += 1,
                NODE_END => open -= 1,
                ESCAPE => {
                    self.byte()?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// Writes a node tree file. Used by tests and tools; servers ship their own files.
pub fn write(identifier: [u8; 4], root: &Node) -> Vec<u8> {
    let mut out = identifier.to_vec();
    write_node(&mut out, root);
    out
}

fn write_node(out: &mut Vec<u8>, node: &Node) {
    out.push(NODE_START);
    out.push(node.kind);
    for &byte in &node.props {
        if matches!(byte, NODE_START | NODE_END | ESCAPE) {
            out.push(ESCAPE);
        }
        out.push(byte);
    }
    for child in &node.children {
        write_node(out, child);
    }
    out.push(NODE_END);
}

/// Reads little-endian values from a node's data.
pub struct Props<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Props<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], DataError> {
        if self.data.len() - self.pos < n {
            return Err(DataError::format("node data ends early"));
        }
        let out = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    pub fn u8(&mut self) -> Result<u8, DataError> {
        Ok(self.bytes(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16, DataError> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }

    pub fn u32(&mut self) -> Result<u32, DataError> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    pub fn string(&mut self) -> Result<String, DataError> {
        let len = usize::from(self.u16()?);
        Ok(self.bytes(len)?.iter().map(|&b| char::from(b)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_with_escapes() {
        let root = Node {
            kind: 0,
            props: vec![1, 0xFE, 0xFF, 0xFD, 2],
            children: vec![
                Node {
                    kind: 0xFE,
                    props: vec![0xFD, 0xFD],
                    children: vec![Node { kind: 3, props: vec![], children: vec![] }],
                },
                Node { kind: 2, props: vec![9], children: vec![] },
            ],
        };
        let bytes = write([0; 4], &root);
        assert_eq!(parse(&bytes).unwrap(), root);
    }

    #[test]
    fn broken_files_are_errors() {
        assert!(parse(&[]).is_err());
        assert!(parse(&[0, 0, 0, 0, 0x01]).is_err());
        assert!(parse(&[0, 0, 0, 0, 0xFE, 0, 1, 2]).is_err());
        assert!(parse(&[0, 0, 0, 0, 0xFE, 0, 0xFD]).is_err());
        let deep: Vec<u8> = [0u8; 4].into_iter().chain(std::iter::repeat_n([0xFE, 0], 100).flatten()).collect();
        assert!(parse(&deep).is_err());
    }

    #[test]
    fn props_reader() {
        let mut p = Props::new(&[7, 1, 2, 1, 0, 0, 0, 2, 0, b'h', b'i']);
        assert_eq!(p.u8().unwrap(), 7);
        assert_eq!(p.u16().unwrap(), 0x0201);
        assert_eq!(p.u32().unwrap(), 1);
        assert_eq!(p.string().unwrap(), "hi");
        assert!(p.is_empty());
        assert!(p.u8().is_err());
    }
}
