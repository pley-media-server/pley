//! A strict reader of the CBOR (RFC 8949) that passkeys send: their
//! attestation objects and public keys (COSE, RFC 9052). Only what WebAuthn
//! uses is read: integers, byte and text strings, arrays, maps and the
//! simple values `false`, `true` and `null`. Every length and integer must be
//! in its shortest form and of definite length (the deterministic encoding
//! CTAP2 requires), a map may not name a key twice, nesting is bounded, and
//! nothing may follow the item read ([`decode`]) unless the caller reads on
//! ([`decode_prefix`]). Tags, floats and indefinite lengths are refused: no
//! authenticator sends them in what Pley reads. Map keys aren't required to
//! be sorted: browsers pass on what authenticators made, and a key order
//! changes nothing Pley reads.

/// What a CBOR item is, as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// An unsigned integer (major type 0).
    Unsigned(u64),
    /// A negative integer (major type 1): -1 - n.
    Negative(u64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Value>),
    Map(Vec<(Value, Value)>),
    Bool(bool),
    Null,
}

impl Value {
    /// The integer, when it is one that fits.
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Value::Unsigned(n) => i64::try_from(n).ok(),
            Value::Negative(n) => i64::try_from(n).ok().map(|n| -1 - n),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    /// The value of a map's key `key`.
    pub fn get(&self, key: &Value) -> Option<&Value> {
        match self {
            Value::Map(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The value of a map's integer key `key` (COSE's labels).
    pub fn get_int(&self, key: i64) -> Option<&Value> {
        self.get(&int(key))
    }

    /// The value of a map's text key `key`.
    pub fn get_text(&self, key: &str) -> Option<&Value> {
        self.get(&Value::Text(key.to_owned()))
    }
}

/// `n` as CBOR would hold it.
pub fn int(n: i64) -> Value {
    if n >= 0 { Value::Unsigned(n as u64) } else { Value::Negative((-1 - n) as u64) }
}

/// Why CBOR wasn't read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub &'static str);

/// Nesting deeper than this is refused (a COSE key is two deep, an
/// attestation object three).
const MAX_DEPTH: usize = 8;
/// Items in an array or entries in a map at most.
const MAX_ITEMS: u64 = 256;

/// The one item `bytes` holds, with nothing after it.
pub fn decode(bytes: &[u8]) -> Result<Value, Error> {
    let (value, used) = decode_prefix(bytes)?;
    if used != bytes.len() {
        return Err(Error("bytes after the CBOR item"));
    }
    Ok(value)
}

/// The item at the start of `bytes`, and how many bytes it took.
pub fn decode_prefix(bytes: &[u8]) -> Result<(Value, usize), Error> {
    let mut reader = Reader { bytes, at: 0 };
    let value = reader.item(0)?;
    Ok((value, reader.at))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Result<u8, Error> {
        let byte = *self.bytes.get(self.at).ok_or(Error("CBOR cut short"))?;
        self.at += 1;
        Ok(byte)
    }

    fn take(&mut self, n: u64) -> Result<&[u8], Error> {
        let n = usize::try_from(n).map_err(|_| Error("CBOR length too large"))?;
        let end = self.at.checked_add(n).ok_or(Error("CBOR length too large"))?;
        let slice = self.bytes.get(self.at..end).ok_or(Error("CBOR cut short"))?;
        self.at = end;
        Ok(slice)
    }

    /// The argument of an item's head with additional information `info`,
    /// which must be in its shortest form.
    fn argument(&mut self, info: u8) -> Result<u64, Error> {
        let (value, least) = match info {
            0..=23 => return Ok(u64::from(info)),
            24 => (u64::from(self.byte()?), 24),
            25 => (u64::from(u16::from_be_bytes(self.take(2)?.try_into().unwrap())), 0x100),
            26 => (u64::from(u32::from_be_bytes(self.take(4)?.try_into().unwrap())), 0x1_0000),
            27 => (u64::from_be_bytes(self.take(8)?.try_into().unwrap()), 0x1_0000_0000),
            31 => return Err(Error("indefinite lengths aren't read")),
            _ => return Err(Error("reserved CBOR head")),
        };
        if value < least {
            return Err(Error("CBOR number not in its shortest form"));
        }
        Ok(value)
    }

    fn item(&mut self, depth: usize) -> Result<Value, Error> {
        if depth > MAX_DEPTH {
            return Err(Error("CBOR nested too deep"));
        }
        let head = self.byte()?;
        let (major, info) = (head >> 5, head & 0x1f);
        if major == 7 {
            return match info {
                20 => Ok(Value::Bool(false)),
                21 => Ok(Value::Bool(true)),
                22 => Ok(Value::Null),
                _ => Err(Error("CBOR floats and other simple values aren't read")),
            };
        }
        let argument = self.argument(info)?;
        match major {
            0 => Ok(Value::Unsigned(argument)),
            1 => Ok(Value::Negative(argument)),
            2 => Ok(Value::Bytes(self.take(argument)?.to_vec())),
            3 => {
                let text = std::str::from_utf8(self.take(argument)?).map_err(|_| Error("CBOR text isn't UTF-8"))?;
                Ok(Value::Text(text.to_owned()))
            }
            4 => {
                if argument > MAX_ITEMS {
                    return Err(Error("CBOR array too long"));
                }
                // Grown as items are read, never from the length a head claims.
                let mut items = Vec::new();
                for _ in 0..argument {
                    items.push(self.item(depth + 1)?);
                }
                Ok(Value::Array(items))
            }
            5 => {
                if argument > MAX_ITEMS {
                    return Err(Error("CBOR map too long"));
                }
                let mut entries: Vec<(Value, Value)> = Vec::new();
                for _ in 0..argument {
                    let key = self.item(depth + 1)?;
                    if !matches!(key, Value::Unsigned(_) | Value::Negative(_) | Value::Text(_)) {
                        return Err(Error("CBOR map keys must be integers or text"));
                    }
                    if entries.iter().any(|(k, _)| *k == key) {
                        return Err(Error("CBOR map names a key twice"));
                    }
                    let value = self.item(depth + 1)?;
                    entries.push((key, value));
                }
                Ok(Value::Map(entries))
            }
            _ => Err(Error("CBOR tags aren't read")),
        }
    }
}

/// CBOR for `value`, in the deterministic encoding (for tests, and for what
/// the server makes itself).
pub fn encode(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write(value, &mut out);
    out
}

fn head(major: u8, n: u64, out: &mut Vec<u8>) {
    let major = major << 5;
    match n {
        0..=23 => out.push(major | n as u8),
        24..=0xff => out.extend([major | 24, n as u8]),
        0x100..=0xffff => {
            out.push(major | 25);
            out.extend((n as u16).to_be_bytes());
        }
        0x1_0000..=0xffff_ffff => {
            out.push(major | 26);
            out.extend((n as u32).to_be_bytes());
        }
        _ => {
            out.push(major | 27);
            out.extend(n.to_be_bytes());
        }
    }
}

fn write(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Unsigned(n) => head(0, *n, out),
        Value::Negative(n) => head(1, *n, out),
        Value::Bytes(bytes) => {
            head(2, bytes.len() as u64, out);
            out.extend(bytes);
        }
        Value::Text(text) => {
            head(3, text.len() as u64, out);
            out.extend(text.as_bytes());
        }
        Value::Array(items) => {
            head(4, items.len() as u64, out);
            items.iter().for_each(|item| write(item, out));
        }
        Value::Map(entries) => {
            head(5, entries.len() as u64, out);
            for (key, value) in entries {
                write(key, out);
                write(value, out);
            }
        }
        Value::Bool(false) => out.push(0xf4),
        Value::Bool(true) => out.push(0xf5),
        Value::Null => out.push(0xf6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rfc_8949_examples() {
        // RFC 8949, Appendix A.
        assert_eq!(decode(&[0x00]).unwrap(), Value::Unsigned(0));
        assert_eq!(decode(&[0x17]).unwrap(), Value::Unsigned(23));
        assert_eq!(decode(&[0x18, 0x18]).unwrap(), Value::Unsigned(24));
        assert_eq!(decode(&[0x19, 0x03, 0xe8]).unwrap(), Value::Unsigned(1000));
        assert_eq!(decode(&[0x20]).unwrap().as_i64(), Some(-1));
        assert_eq!(decode(&[0x38, 0x63]).unwrap().as_i64(), Some(-100));
        assert_eq!(decode(&[0x39, 0x01, 0x00]).unwrap().as_i64(), Some(-257));
        assert_eq!(decode(&[0x44, 1, 2, 3, 4]).unwrap(), Value::Bytes(vec![1, 2, 3, 4]));
        assert_eq!(decode(&[0x64, 0x49, 0x45, 0x54, 0x46]).unwrap(), Value::Text("IETF".into()));
        assert_eq!(
            decode(&[0x83, 0x01, 0x02, 0x03]).unwrap(),
            Value::Array(vec![Value::Unsigned(1), Value::Unsigned(2), Value::Unsigned(3)])
        );
        let map = decode(&[0xa2, 0x61, 0x61, 0x01, 0x61, 0x62, 0x82, 0x02, 0x03]).unwrap();
        assert_eq!(map.get_text("a"), Some(&Value::Unsigned(1)));
        assert_eq!((decode(&[0xf4]).unwrap(), decode(&[0xf5]).unwrap()), (Value::Bool(false), Value::Bool(true)));
    }

    #[test]
    fn refuses_what_isnt_strict() {
        for (bytes, why) in [
            (&[0x18, 0x17][..], "a number that fits the head"),
            (&[0x19, 0x00, 0x18], "two bytes for one"),
            (&[0x1a, 0x00, 0x00, 0xff, 0xff], "four bytes for two"),
            (&[0x5f, 0x41, 0x00, 0xff], "an indefinite byte string"),
            (&[0x9f, 0xff], "an indefinite array"),
            (&[0xc1, 0x00], "a tag"),
            (&[0xf9, 0x3c, 0x00], "a float"),
            (&[0x44, 1, 2, 3], "cut short"),
            (&[0x00, 0x00], "a second item"),
            (&[0xa2, 0x01, 0x00, 0x01, 0x00], "a key twice"),
            (&[0xa1, 0x41, 0x00, 0x00], "a byte string key"),
            (&[0x62, 0xff, 0xfe], "text that isn't UTF-8"),
            (&[], "nothing"),
        ] {
            assert!(decode(bytes).is_err(), "{why}");
        }
        let deep = [vec![0x81; MAX_DEPTH + 2], vec![0x00]].concat();
        assert!(decode(&deep).is_err(), "nesting");
        // A huge length is refused, not allocated.
        assert!(decode(&[0x5b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]).is_err());
        assert!(decode(&[0x9b, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00]).is_err());
    }

    #[test]
    fn writes_what_it_reads() {
        let value = Value::Map(vec![
            (int(1), int(2)),
            (int(-1), Value::Bytes(vec![7; 300])),
            (Value::Text("t".into()), Value::Array(vec![Value::Null, Value::Bool(true), int(70_000)])),
            (int(-257), int(-1_000_000_000_000)),
        ]);
        assert_eq!(decode(&encode(&value)).unwrap(), value);
        let (read, used) = decode_prefix(&[encode(&int(5)), vec![0xff]].concat()).unwrap();
        assert_eq!((read, used), (int(5), 1));
    }
}
