//! A strict reader and a canonical writer for the part of CBOR (RFC 8949)
//! WebAuthn uses: attestation objects, COSE keys and authenticator extension
//! maps ([`crate::passkey`]). Written here instead of pulled in as a crate,
//! so the passkey verifier depends on nothing but `ring`.
//!
//! The reader accepts definite-length items only (CTAP2 canonical CBOR has no
//! other kind): integers, byte and text strings, arrays, maps, `false`,
//! `true`, `null`, `undefined` and floats (kept as raw bits, never read).
//! It refuses tags, other simple values, indefinite lengths, reserved
//! additional information, invalid UTF-8, duplicate map keys, nesting deeper
//! than [`MAX_DEPTH`] and lengths beyond the input; nesting depth,
//! remaining-length checks and capped preallocation keep memory bounded.

use std::collections::HashSet;
use std::fmt;

/// Deepest nesting the reader follows (a COSE key is depth 2, an extension
/// map rarely more than 4).
pub const MAX_DEPTH: usize = 16;

/// One CBOR data item.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Value {
    /// Major types 0 and 1: `-2^64 ..= 2^64 - 1`.
    Integer(i128),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Value>),
    /// Entries in the order they were read (keys are unique).
    Map(Vec<(Value, Value)>),
    Bool(bool),
    Null,
    Undefined,
    /// A half, single or double float as its raw bits (never interpreted).
    Float(u64),
}

/// Why the reader refused its input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CborError {
    /// The input ended inside an item.
    Truncated,
    /// A tag, an indefinite length, a reserved or unsupported simple value.
    Unsupported,
    InvalidUtf8,
    DuplicateKey,
    TooDeep,
    /// Bytes are left after the one item [`decode`] expects.
    TrailingBytes,
}

impl fmt::Display for CborError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CborError::Truncated => "truncated CBOR item",
            CborError::Unsupported => "unsupported CBOR item",
            CborError::InvalidUtf8 => "CBOR text is not UTF-8",
            CborError::DuplicateKey => "duplicate CBOR map key",
            CborError::TooDeep => "CBOR nesting too deep",
            CborError::TrailingBytes => "bytes after the CBOR item",
        })
    }
}

impl std::error::Error for CborError {}

impl Value {
    /// The value of `key` in a map (`None` for anything else).
    pub fn get(&self, key: &Value) -> Option<&Value> {
        match self {
            Value::Map(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The value of the integer key `key` in a map (COSE labels).
    pub fn get_int(&self, key: i128) -> Option<&Value> {
        self.get(&Value::Integer(key))
    }

    /// The value of the text key `key` in a map.
    pub fn get_text(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Map(entries) => entries
                .iter()
                .find(|(k, _)| matches!(k, Value::Text(t) if t == key))
                .map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_integer(&self) -> Option<i128> {
        match self {
            Value::Integer(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn as_map(&self) -> Option<&[(Value, Value)]> {
        match self {
            Value::Map(entries) => Some(entries),
            _ => None,
        }
    }
}

struct Reader<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn remaining(&self) -> usize {
        self.input.len() - self.pos
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], CborError> {
        if n > self.remaining() {
            return Err(CborError::Truncated);
        }
        let slice = &self.input[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn byte(&mut self) -> Result<u8, CborError> {
        Ok(self.take(1)?[0])
    }

    fn uint(&mut self, n: usize) -> Result<u64, CborError> {
        Ok(self
            .take(n)?
            .iter()
            .fold(0u64, |acc, b| (acc << 8) | u64::from(*b)))
    }

    /// The argument of an initial byte with additional information `info`.
    fn argument(&mut self, info: u8) -> Result<u64, CborError> {
        match info {
            0..=23 => Ok(u64::from(info)),
            24 => self.uint(1),
            25 => self.uint(2),
            26 => self.uint(4),
            27 => self.uint(8),
            // 28..=30 are reserved, 31 is an indefinite length.
            _ => Err(CborError::Unsupported),
        }
    }

    /// A length that fits in what is left of the input, at `per_item` bytes
    /// at least per element.
    fn length(&mut self, info: u8, per_item: usize) -> Result<usize, CborError> {
        let n = usize::try_from(self.argument(info)?).map_err(|_| CborError::Truncated)?;
        if n.checked_mul(per_item)
            .is_none_or(|need| need > self.remaining())
        {
            return Err(CborError::Truncated);
        }
        Ok(n)
    }

    fn item(&mut self, depth: usize) -> Result<Value, CborError> {
        if depth > MAX_DEPTH {
            return Err(CborError::TooDeep);
        }
        let initial = self.byte()?;
        let major = initial >> 5;
        let info = initial & 0x1f;
        match major {
            0 => Ok(Value::Integer(i128::from(self.argument(info)?))),
            1 => Ok(Value::Integer(-1 - i128::from(self.argument(info)?))),
            2 => {
                let n = self.length(info, 1)?;
                Ok(Value::Bytes(self.take(n)?.to_vec()))
            }
            3 => {
                let n = self.length(info, 1)?;
                let text =
                    std::str::from_utf8(self.take(n)?).map_err(|_| CborError::InvalidUtf8)?;
                Ok(Value::Text(text.to_owned()))
            }
            4 => {
                let n = self.length(info, 1)?;
                let mut items = Vec::with_capacity(n.min(64));
                for _ in 0..n {
                    items.push(self.item(depth + 1)?);
                }
                Ok(Value::Array(items))
            }
            5 => {
                let n = self.length(info, 2)?;
                let mut entries: Vec<(Value, Value)> = Vec::with_capacity(n.min(64));
                let mut seen = HashSet::with_capacity(n.min(64));
                for _ in 0..n {
                    let key = self.item(depth + 1)?;
                    if !seen.insert(key.clone()) {
                        return Err(CborError::DuplicateKey);
                    }
                    let value = self.item(depth + 1)?;
                    entries.push((key, value));
                }
                Ok(Value::Map(entries))
            }
            7 => match info {
                20 => Ok(Value::Bool(false)),
                21 => Ok(Value::Bool(true)),
                22 => Ok(Value::Null),
                23 => Ok(Value::Undefined),
                25 => Ok(Value::Float(self.uint(2)?)),
                26 => Ok(Value::Float(self.uint(4)?)),
                27 => Ok(Value::Float(self.uint(8)?)),
                _ => Err(CborError::Unsupported),
            },
            // Major type 6: tags.
            _ => Err(CborError::Unsupported),
        }
    }
}

/// Reads one item from the start of `input`: the item and how many bytes it
/// took (the rest of `input` is left alone).
pub fn decode_prefix(input: &[u8]) -> Result<(Value, usize), CborError> {
    let mut reader = Reader { input, pos: 0 };
    let value = reader.item(0)?;
    Ok((value, reader.pos))
}

/// Reads exactly one item that spans all of `input`.
pub fn decode(input: &[u8]) -> Result<Value, CborError> {
    let (value, used) = decode_prefix(input)?;
    if used != input.len() {
        return Err(CborError::TrailingBytes);
    }
    Ok(value)
}

fn head(out: &mut Vec<u8>, major: u8, n: u64) {
    let major = major << 5;
    if n < 24 {
        out.push(major | n as u8);
    } else if n <= 0xff {
        out.push(major | 24);
        out.push(n as u8);
    } else if n <= 0xffff {
        out.push(major | 25);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else if n <= 0xffff_ffff {
        out.push(major | 26);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    } else {
        out.push(major | 27);
        out.extend_from_slice(&n.to_be_bytes());
    }
}

fn write(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Integer(n) if *n >= 0 => head(out, 0, u64::try_from(*n).unwrap_or(u64::MAX)),
        Value::Integer(n) => head(out, 1, u64::try_from(-1 - *n).unwrap_or(u64::MAX)),
        Value::Bytes(b) => {
            head(out, 2, b.len() as u64);
            out.extend_from_slice(b);
        }
        Value::Text(t) => {
            head(out, 3, t.len() as u64);
            out.extend_from_slice(t.as_bytes());
        }
        Value::Array(items) => {
            head(out, 4, items.len() as u64);
            for item in items {
                write(out, item);
            }
        }
        Value::Map(entries) => {
            // CTAP2 canonical order: shorter encoded keys first, then bytewise.
            let mut encoded: Vec<(Vec<u8>, &Value)> =
                entries.iter().map(|(k, v)| (encode(k), v)).collect();
            encoded.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)));
            head(out, 5, encoded.len() as u64);
            for (key, value) in encoded {
                out.extend_from_slice(&key);
                write(out, value);
            }
        }
        Value::Bool(false) => out.push(0xf4),
        Value::Bool(true) => out.push(0xf5),
        Value::Null => out.push(0xf6),
        Value::Undefined => out.push(0xf7),
        Value::Float(bits) => {
            out.push(0xfb);
            out.extend_from_slice(&bits.to_be_bytes());
        }
    }
}

/// The canonical encoding of `value`: definite lengths, the shortest
/// argument form and map keys in CTAP2 canonical order.
pub fn encode(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write(&mut out, value);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hexed(value: &Value) -> String {
        hex::encode(encode(value))
    }

    fn read(hex_text: &str) -> Result<Value, CborError> {
        decode(&hex::decode(hex_text).unwrap())
    }

    /// RFC 8949 appendix A (the items this subset carries).
    #[test]
    fn rfc_8949_examples_round_trip() {
        let int = |n: i128| Value::Integer(n);
        for (value, encoded) in [
            (int(0), "00"),
            (int(1), "01"),
            (int(10), "0a"),
            (int(23), "17"),
            (int(24), "1818"),
            (int(25), "1819"),
            (int(100), "1864"),
            (int(1000), "1903e8"),
            (int(1_000_000), "1a000f4240"),
            (int(1_000_000_000_000), "1b000000e8d4a51000"),
            (int(18_446_744_073_709_551_615), "1bffffffffffffffff"),
            (int(-18_446_744_073_709_551_616), "3bffffffffffffffff"),
            (int(-1), "20"),
            (int(-10), "29"),
            (int(-100), "3863"),
            (int(-1000), "3903e7"),
            (Value::Bool(false), "f4"),
            (Value::Bool(true), "f5"),
            (Value::Null, "f6"),
            (Value::Undefined, "f7"),
            (Value::Bytes(vec![]), "40"),
            (Value::Bytes(vec![1, 2, 3, 4]), "4401020304"),
            (Value::Text(String::new()), "60"),
            (Value::Text("a".into()), "6161"),
            (Value::Text("IETF".into()), "6449455446"),
            (Value::Text("\u{fc}".into()), "62c3bc"),
            (Value::Text("\u{6c34}".into()), "63e6b0b4"),
            (Value::Array(vec![]), "80"),
            (Value::Array(vec![int(1), int(2), int(3)]), "83010203"),
            (Value::Map(vec![]), "a0"),
            (
                Value::Map(vec![(int(1), int(2)), (int(3), int(4))]),
                "a201020304",
            ),
            (
                Value::Map(vec![
                    (Value::Text("a".into()), int(1)),
                    (Value::Text("b".into()), Value::Array(vec![int(2), int(3)])),
                ]),
                "a26161016162820203",
            ),
        ] {
            assert_eq!(hexed(&value), encoded, "{value:?}");
            assert_eq!(read(encoded).unwrap(), value, "{encoded}");
        }
        // Floats are kept as bits (1.5 as a half, 100000.0 as a single).
        assert_eq!(read("f93e00").unwrap(), Value::Float(0x3e00));
        assert_eq!(read("fa47c35000").unwrap(), Value::Float(0x47c3_5000));
        // A longer argument than needed still reads (only the writer is canonical).
        assert_eq!(read("1800").unwrap(), int(0));
    }

    #[test]
    fn maps_are_written_in_ctap2_canonical_order() {
        let int = |n: i128| Value::Integer(n);
        let cose = Value::Map(vec![
            (int(-3), Value::Bytes(vec![3])),
            (int(-1), int(1)),
            (int(3), int(-7)),
            (int(1), int(2)),
            (int(-2), Value::Bytes(vec![2])),
        ]);
        // 1, 3, -1, -2, -3: the order a COSE key is always written in.
        assert_eq!(hexed(&cose), "a5010203262001214102224103");
        let object = Value::Map(vec![
            (Value::Text("authData".into()), Value::Bytes(vec![])),
            (Value::Text("fmt".into()), Value::Text("none".into())),
            (Value::Text("attStmt".into()), Value::Map(vec![])),
        ]);
        let decoded = decode(&encode(&object)).unwrap();
        let order: Vec<&str> = decoded
            .as_map()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_text().unwrap())
            .collect();
        assert_eq!(order, ["fmt", "attStmt", "authData"]);
    }

    #[test]
    fn the_reader_refuses_what_it_does_not_carry() {
        for (input, error) in [
            ("", CborError::Truncated),
            ("18", CborError::Truncated),
            ("19 01", CborError::Truncated),
            ("44 0102", CborError::Truncated),
            ("62 c3", CborError::Truncated),
            ("83 0102", CborError::Truncated),
            ("a2 0102 03", CborError::Truncated),
            // A length far beyond the input never allocates.
            ("5b ffffffffffffffff", CborError::Truncated),
            ("9b ffffffffffffffff", CborError::Truncated),
            ("bb 7fffffffffffffff", CborError::Truncated),
            // Indefinite lengths, reserved additional information, tags,
            // simple values outside false/true/null/undefined.
            ("5f 41 01 ff", CborError::Unsupported),
            ("9f ff", CborError::Unsupported),
            ("bf ff", CborError::Unsupported),
            ("1c", CborError::Unsupported),
            ("c1 1a 514b67b0", CborError::Unsupported),
            ("f0", CborError::Unsupported),
            ("f8 20", CborError::Unsupported),
            ("ff", CborError::Unsupported),
            ("62 c328", CborError::InvalidUtf8),
            ("a2 01 02 01 03", CborError::DuplicateKey),
            ("a2 00 01 18 00 02", CborError::DuplicateKey),
            ("a2 61 61 01 61 61 02", CborError::DuplicateKey),
            ("00 00", CborError::TrailingBytes),
        ] {
            assert_eq!(read(&input.replace(' ', "")), Err(error), "{input}");
        }
        // Deeply nested huge map headers (`b9 5dc0` = 24,000 entries) fail
        // without preallocating `n` slots per level.
        assert_eq!(read(&"b95dc0".repeat(MAX_DEPTH)), Err(CborError::Truncated));
        let mut nested = hex::decode("b95dc0".repeat(MAX_DEPTH)).unwrap();
        for i in 0..12_000u16 {
            nested.push(0x19);
            nested.extend_from_slice(&i.to_be_bytes());
            nested.push(0x00);
        }
        assert_eq!(decode(&nested), Err(CborError::Truncated));

        // Larger maps also reject duplicate keys (including non-canonical ones).
        let mut large_dup = vec![0xb9];
        large_dup.extend_from_slice(&1001u16.to_be_bytes());
        for i in 0..1000u16 {
            large_dup.push(0x19);
            large_dup.extend_from_slice(&i.to_be_bytes());
            large_dup.push(0x00);
        }
        large_dup.extend_from_slice(&[0x00, 0x01]);
        assert_eq!(decode(&large_dup), Err(CborError::DuplicateKey));

        let deep = format!("{}00", "81".repeat(MAX_DEPTH + 1));
        assert_eq!(read(&deep), Err(CborError::TooDeep));
        let fine = format!("{}00", "81".repeat(MAX_DEPTH));
        assert!(read(&fine).is_ok());
        // `decode_prefix` leaves the rest alone and says how much it read.
        let (value, used) = decode_prefix(&hex::decode("a10102ffff").unwrap()).unwrap();
        assert_eq!(used, 3);
        assert_eq!(value.get_int(1), Some(&Value::Integer(2)));
    }

    #[test]
    fn lookups_read_maps_only() {
        let map = read(
            "a2 01 02 63 66 6d 74 64 6e 6f 6e 65"
                .replace(' ', "")
                .as_str(),
        )
        .unwrap();
        assert_eq!(map.get_int(1).and_then(Value::as_integer), Some(2));
        assert_eq!(map.get_text("fmt").and_then(Value::as_text), Some("none"));
        assert_eq!(map.get_text("attStmt"), None);
        assert_eq!(Value::Integer(1).get_int(1), None);
        assert_eq!(Value::Integer(1).as_bytes(), None);
        assert_eq!(Value::Bytes(vec![1]).as_bytes(), Some(&[1u8][..]));
    }
}
