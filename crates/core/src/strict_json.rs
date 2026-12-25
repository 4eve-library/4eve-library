//! Strict JSON parsing and deterministic serialization for protocol documents.
//!
//! Protocol documents must be UTF-8 without BOM, contain no duplicate keys,
//! no fractional or exponent numbers, integers within +/-(2^53-1), printable
//! ASCII object keys, no U+0000 in strings, and bounded nesting and sizes.

use crate::error::{Code, Error, Result};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::fmt;

pub const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_bytes: usize,
    pub max_depth: usize,
    pub max_string_bytes: usize,
    pub max_entries: usize,
}

impl Limits {
    /// Limits for manifests such as format.json, release.json, trust.json and signatures.
    pub const DOCUMENT: Limits = Limits { max_bytes: 16 * 1024 * 1024, max_depth: 32, max_string_bytes: 1024 * 1024, max_entries: 1_000_000 };
    /// Limits for one NDJSON record line.
    pub const RECORD: Limits = Limits { max_bytes: 1024 * 1024, max_depth: 16, max_string_bytes: 256 * 1024, max_entries: 10_000 };
}

const ERR_SEP: &str = "\u{1f}";

fn tagged(code: Code, msg: impl fmt::Display) -> String {
    format!("{}{}{}", code.as_str(), ERR_SEP, msg)
}

/// Parse a protocol document strictly.
pub fn parse(bytes: &[u8], limits: &Limits) -> Result<Value> {
    if bytes.len() > limits.max_bytes {
        return Err(Error::new(Code::JsonTooLarge, format!("document is {} bytes; limit is {}", bytes.len(), limits.max_bytes)));
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err(Error::new(Code::JsonBom, "document starts with a UTF-8 byte order mark"));
    }
    let text = std::str::from_utf8(bytes).map_err(|e| Error::new(Code::JsonInvalidUtf8, format!("invalid UTF-8 at byte {}", e.valid_up_to())))?;
    let mut de = serde_json::Deserializer::from_str(text);
    let value = StrictSeed { depth: 0, limits }.deserialize(&mut de).map_err(map_serde_error)?;
    de.end().map_err(map_serde_error)?;
    Ok(value)
}

/// Parse and deserialize into a typed structure after strict checks.
pub fn parse_typed<T: serde::de::DeserializeOwned>(bytes: &[u8], limits: &Limits) -> Result<T> {
    let value = parse(bytes, limits)?;
    serde_json::from_value(value).map_err(|e| Error::new(Code::SchemaInvalid, e.to_string()))
}

fn map_serde_error(err: serde_json::Error) -> Error {
    let text = err.to_string();
    if let Some((code_text, rest)) = text.split_once(ERR_SEP) {
        if let Some(code) = Code::parse(code_text) {
            return Error::new(code, rest.to_string());
        }
    }
    Error::new(Code::JsonInvalid, text)
}

struct StrictSeed<'a> {
    depth: usize,
    limits: &'a Limits,
}

impl<'de> DeserializeSeed<'de> for StrictSeed<'_> {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(StrictVisitor { depth: self.depth, limits: self.limits })
    }
}

struct StrictVisitor<'a> {
    depth: usize,
    limits: &'a Limits,
}

impl StrictVisitor<'_> {
    fn check_string<E: de::Error>(&self, s: &str) -> Result<(), E> {
        if s.len() > self.limits.max_string_bytes {
            return Err(E::custom(tagged(Code::JsonTooLarge, "string exceeds size limit")));
        }
        if s.contains('\u{0}') {
            return Err(E::custom(tagged(Code::JsonStringInvalid, "string contains U+0000")));
        }
        Ok(())
    }

    fn check_int<E: de::Error>(v: i128) -> Result<Value, E> {
        if v > i128::from(MAX_SAFE_INTEGER) || v < -i128::from(MAX_SAFE_INTEGER) {
            return Err(E::custom(tagged(Code::JsonIntegerOutOfRange, format!("integer {v} is out of range"))));
        }
        Ok(Value::from(v as i64))
    }
}

impl<'de> Visitor<'de> for StrictVisitor<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a strict JSON value")
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Value, E> {
        Self::check_int(i128::from(v))
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Value, E> {
        Self::check_int(i128::from(v))
    }
    fn visit_f64<E: de::Error>(self, _v: f64) -> Result<Value, E> {
        Err(E::custom(tagged(Code::JsonFloatNotAllowed, "fractional or exponent numbers are not allowed")))
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Value, E> {
        self.check_string(v)?;
        Ok(Value::String(v.to_owned()))
    }
    fn visit_string<E: de::Error>(self, v: String) -> Result<Value, E> {
        self.check_string(&v)?;
        Ok(Value::String(v))
    }
    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_none<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let depth = self.depth + 1;
        if depth > self.limits.max_depth {
            return Err(de::Error::custom(tagged(Code::JsonTooDeep, format!("nesting exceeds {}", self.limits.max_depth))));
        }
        let mut out = Vec::new();
        while let Some(v) = seq.next_element_seed(StrictSeed { depth, limits: self.limits })? {
            if out.len() >= self.limits.max_entries {
                return Err(de::Error::custom(tagged(Code::JsonTooLarge, "array exceeds entry limit")));
            }
            out.push(v);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let depth = self.depth + 1;
        if depth > self.limits.max_depth {
            return Err(de::Error::custom(tagged(Code::JsonTooDeep, format!("nesting exceeds {}", self.limits.max_depth))));
        }
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if key.is_empty() || !key.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
                return Err(de::Error::custom(tagged(Code::JsonKeyInvalid, "object keys must be non-empty printable ASCII")));
            }
            if out.contains_key(&key) {
                return Err(de::Error::custom(tagged(Code::JsonDuplicateKey, format!("duplicate key \"{key}\""))));
            }
            if out.len() >= self.limits.max_entries {
                return Err(de::Error::custom(tagged(Code::JsonTooLarge, "object exceeds entry limit")));
            }
            let value = map.next_value_seed(StrictSeed { depth, limits: self.limits })?;
            out.insert(key, value);
        }
        Ok(Value::Object(out))
    }
}

/// Reject values that cannot appear in protocol documents (fractional numbers).
pub fn ensure_protocol_safe(value: &Value) -> Result<()> {
    match value {
        Value::Number(n) => {
            if n.is_f64() {
                return Err(Error::new(Code::JsonFloatNotAllowed, "fractional number in protocol value"));
            }
            let v = n.as_i64().map(i128::from).or_else(|| n.as_u64().map(i128::from)).unwrap_or(i128::MAX);
            if v.abs() > i128::from(MAX_SAFE_INTEGER) {
                return Err(Error::new(Code::JsonIntegerOutOfRange, "integer out of range"));
            }
            Ok(())
        }
        Value::Array(items) => items.iter().try_for_each(ensure_protocol_safe),
        Value::Object(map) => map.values().try_for_each(ensure_protocol_safe),
        _ => Ok(()),
    }
}

/// Deterministic document form: keys sorted, two-space indentation, LF line ends, final LF.
pub fn to_document_bytes<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    let value = serde_json::to_value(value).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    ensure_protocol_safe(&value)?;
    let mut out = serde_json::to_vec_pretty(&value).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    out.push(b'\n');
    Ok(out)
}

/// Deterministic compact form used for NDJSON record lines (no trailing newline).
pub fn to_canonical_line<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    let value = serde_json::to_value(value).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    ensure_protocol_safe(&value)?;
    serde_json::to_vec(&value).map_err(|e| Error::new(Code::Internal, e.to_string()))
}

/// Parse NDJSON: LF-terminated lines, each a strict JSON object; empty lines are rejected.
pub fn parse_ndjson(bytes: &[u8], limits: &Limits) -> Result<Vec<Value>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if !bytes.ends_with(b"\n") {
        return Err(Error::new(Code::SchemaInvalid, "NDJSON must end with a line feed"));
    }
    let mut out = Vec::new();
    for (index, line) in bytes[..bytes.len() - 1].split(|b| *b == b'\n').enumerate() {
        if line.is_empty() || line.ends_with(b"\r") {
            return Err(Error::new(Code::SchemaInvalid, format!("line {} is empty or uses CRLF", index + 1)));
        }
        let value = parse(line, limits).map_err(|e| Error::new(e.code, format!("line {}: {}", index + 1, e.message)))?;
        if !value.is_object() {
            return Err(Error::new(Code::SchemaInvalid, format!("line {} is not a JSON object", index + 1)));
        }
        out.push(value);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code_of(input: &[u8]) -> Code {
        parse(input, &Limits::DOCUMENT).expect_err("should fail").code
    }

    #[test]
    fn accepts_plain_documents() {
        let v = parse(br#"{"a":1,"b":[true,null,"x\u0041"],"c":{"d":-5}}"#, &Limits::DOCUMENT).expect("valid");
        assert_eq!(v["b"][2], "xA");
        assert_eq!(v["c"]["d"], -5);
    }

    #[test]
    fn rejects_duplicates_even_when_escaped() {
        assert_eq!(code_of(br#"{"a":1,"a":2}"#), Code::JsonDuplicateKey);
        assert_eq!(code_of(br#"{"a":1,"\u0061":2}"#), Code::JsonDuplicateKey);
        assert_eq!(code_of(br#"{"x":{"k":1,"k":1}}"#), Code::JsonDuplicateKey);
    }

    #[test]
    fn rejects_unsafe_numbers_and_encodings() {
        assert_eq!(code_of(br#"{"a":1.5}"#), Code::JsonFloatNotAllowed);
        assert_eq!(code_of(br#"{"a":1e3}"#), Code::JsonFloatNotAllowed);
        assert_eq!(code_of(br#"{"a":9007199254740992}"#), Code::JsonIntegerOutOfRange);
        assert_eq!(code_of(b"\xEF\xBB\xBF{}"), Code::JsonBom);
        assert_eq!(code_of(b"{\"a\":\"\xff\"}"), Code::JsonInvalidUtf8);
        assert_eq!(code_of(br#"{"a":"\u0000"}"#), Code::JsonStringInvalid);
        assert_eq!(code_of("{\"é\":1}".as_bytes()), Code::JsonKeyInvalid);
        assert_eq!(code_of(br#"{"a":NaN}"#), Code::JsonInvalid);
        assert_eq!(code_of(br#"{"a":1} x"#), Code::JsonInvalid);
    }

    #[test]
    fn rejects_excessive_depth() {
        let deep = format!("{}{}", "[".repeat(40), "]".repeat(40));
        assert_eq!(code_of(deep.as_bytes()), Code::JsonTooDeep);
    }

    #[test]
    fn document_form_is_deterministic_and_sorted() {
        let v = serde_json::json!({"b": 1, "a": {"z": "ă", "c": []}});
        let bytes = to_document_bytes(&v).expect("serialize");
        assert_eq!(String::from_utf8(bytes).expect("utf8"), "{\n  \"a\": {\n    \"c\": [],\n    \"z\": \"ă\"\n  },\n  \"b\": 1\n}\n");
        assert_eq!(to_canonical_line(&v).expect("line"), "{\"a\":{\"c\":[],\"z\":\"ă\"},\"b\":1}".as_bytes());
    }

    #[test]
    fn ndjson_requires_strict_lines() {
        assert_eq!(parse_ndjson(b"{\"a\":1}\n{\"b\":2}\n", &Limits::RECORD).expect("ok").len(), 2);
        assert!(parse_ndjson(b"{\"a\":1}", &Limits::RECORD).is_err());
        assert!(parse_ndjson(b"{\"a\":1}\n\n", &Limits::RECORD).is_err());
        assert!(parse_ndjson(b"{\"a\":1}\r\n", &Limits::RECORD).is_err());
        assert!(parse_ndjson(b"[1]\n", &Limits::RECORD).is_err());
    }

    proptest::proptest! {
        #[test]
        fn canonical_line_round_trips(keys in proptest::collection::btree_map("[a-z]{1,8}", -1000i64..1000, 0..8)) {
            let value = serde_json::to_value(&keys).expect("value");
            let line = to_canonical_line(&value).expect("line");
            let parsed = parse(&line, &Limits::RECORD).expect("parse");
            proptest::prop_assert_eq!(parsed, value);
        }
    }
}
