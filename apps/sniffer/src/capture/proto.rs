//! Schema-less protobuf decoding.
//!
//! Dofus 3 speaks protobuf, but we don't have its `.proto` files. Protobuf
//! is still readable without them: every field on the wire starts with a tag
//! that holds its number and how its value is encoded. So we can walk any
//! message and get back a tree of numbered fields, which is enough to look
//! for type names, prices and item ids by eye.

use std::fmt::{self, Write as _};

/// Deepest nesting we try to decode, so a hostile frame can't blow the stack.
const MAX_DEPTH: usize = 16;

/// One decoded field: its number in the message, and its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Field {
    /// The field number from the tag (`1`, `2`, …).
    pub(crate) number: u32,
    /// What the field holds.
    pub(crate) value: Value,
}

/// A field's value, guessed from its wire type and its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    /// Wire type 0: an integer (`int32`, `int64`, `uint*`, `bool`, `enum`…).
    Varint(u64),
    /// Wire type 1: eight raw bytes (`fixed64`, `double`).
    Fixed64(u64),
    /// Wire type 5: four raw bytes (`fixed32`, `float`).
    Fixed32(u32),
    /// Wire type 2 whose bytes are readable text.
    Text(String),
    /// Wire type 2 whose bytes decode as a nested message.
    /// The same bytes can also read as a packed list of varints; when they
    /// do, that reading is kept too, so a search finds numbers either way.
    Message(Vec<Field>, Option<Vec<u64>>),
    /// Wire type 2 that reads as a list of varints: a `packed` repeated
    /// integer field, like a list of prices.
    Packed(Vec<u64>),
    /// Wire type 2 that is neither text, a message nor a packed list.
    Bytes(Vec<u8>),
}

/// Reads a base-128 varint from the start of `bytes`.
///
/// Returns the value and how many bytes it took, or `None` if `bytes` ends
/// before the varint does or it runs past 64 bits.
#[must_use]
pub(crate) fn read_varint(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut value: u64 = 0;
    for (index, byte) in bytes.iter().enumerate().take(10) {
        value |= u64::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Some((value, index + 1));
        }
    }
    None
}

/// Decodes `bytes` as one protobuf message, or `None` if it isn't one.
///
/// Every byte has to be consumed, so random data is rejected quickly.
#[must_use]
pub(crate) fn decode(bytes: &[u8]) -> Option<Vec<Field>> {
    decode_at(bytes, 0)
}

/// [`decode`], `depth` levels down.
fn decode_at(mut bytes: &[u8], depth: usize) -> Option<Vec<Field>> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut fields = Vec::new();
    while !bytes.is_empty() {
        let (tag, used) = read_varint(bytes)?;
        bytes = bytes.get(used..)?;
        let number = u32::try_from(tag >> 3).ok().filter(|n| *n != 0)?;
        let value = match tag & 0x7 {
            0 => {
                let (value, used) = read_varint(bytes)?;
                bytes = bytes.get(used..)?;
                Value::Varint(value)
            }
            1 => {
                let (raw, rest) = bytes.split_first_chunk::<8>()?;
                bytes = rest;
                Value::Fixed64(u64::from_le_bytes(*raw))
            }
            2 => {
                let (len, used) = read_varint(bytes)?;
                bytes = bytes.get(used..)?;
                let len = usize::try_from(len).ok()?;
                let (inner, rest) = bytes.split_at_checked(len)?;
                bytes = rest;
                classify(inner, depth)
            }
            5 => {
                let (raw, rest) = bytes.split_first_chunk::<4>()?;
                bytes = rest;
                Value::Fixed32(u32::from_le_bytes(*raw))
            }
            // 3 and 4 are the long-deprecated groups; anything else is invalid.
            _ => return None,
        };
        fields.push(Field { number, value });
    }
    Some(fields)
}

/// Guesses what a length-delimited value is: text first, then a message.
fn classify(bytes: &[u8], depth: usize) -> Value {
    if let Ok(text) = std::str::from_utf8(bytes)
        && !text.is_empty()
        && text.chars().all(|c| !c.is_control())
    {
        return Value::Text(text.to_owned());
    }
    match decode_at(bytes, depth + 1) {
        Some(fields) if !fields.is_empty() => Value::Message(fields, packed(bytes)),
        _ => packed(bytes).map_or_else(|| Value::Bytes(bytes.to_vec()), Value::Packed),
    }
}

/// Reads `bytes` as back-to-back varints, or `None` if they don't fit.
fn packed(mut bytes: &[u8]) -> Option<Vec<u64>> {
    let mut values = Vec::new();
    while !bytes.is_empty() {
        let (value, used) = read_varint(bytes)?;
        values.push(value);
        bytes = bytes.get(used..)?;
    }
    (!values.is_empty()).then_some(values)
}

/// A value read as a packed list of integers, whatever the decoder first
/// guessed it was (short lists can look like text or a message).
pub(crate) fn packed_reading(value: &Value) -> Option<Vec<u64>> {
    match value {
        Value::Packed(values) | Value::Message(_, Some(values)) => Some(values.clone()),
        Value::Text(text) => packed(text.as_bytes()),
        Value::Varint(_)
        | Value::Fixed64(_)
        | Value::Fixed32(_)
        | Value::Message(_, None)
        | Value::Bytes(_) => None,
    }
}

/// Every text value in `fields`, depth first.
pub(crate) fn texts(fields: &[Field]) -> Vec<&str> {
    let mut found = Vec::new();
    walk(fields, &mut Vec::new(), &mut |_, value| {
        if let Value::Text(text) = value {
            found.push(text.as_str());
        }
    });
    found
}

/// Paths (like `1.2.4`) of every integer field equal to `needle`.
///
/// Matches the raw varint, its zigzag (`sint*`) reading, and fixed-width
/// fields (as integers and as floats), and every entry of packed lists,
/// since we don't know which encoding Ankama picked for a price.
pub(crate) fn find_number(fields: &[Field], needle: u64) -> Vec<String> {
    let mut found = Vec::new();
    walk(fields, &mut Vec::new(), &mut |path, value| {
        let hit = match value {
            Value::Varint(raw) => *raw == needle || zigzag(*raw) == i128::from(needle),
            Value::Fixed64(raw) => *raw == needle || float_is(f64::from_bits(*raw), needle),
            Value::Fixed32(raw) => {
                u64::from(*raw) == needle || float_is(f64::from(f32::from_bits(*raw)), needle)
            }
            Value::Packed(values) | Value::Message(_, Some(values)) => values.contains(&needle),
            Value::Text(_) | Value::Message(_, None) | Value::Bytes(_) => false,
        };
        if hit {
            found.push(path_string(path));
        }
    });
    found
}

/// Whether the float `value` is exactly the whole number `needle`.
#[allow(clippy::cast_precision_loss, clippy::float_cmp)]
fn float_is(value: f64, needle: u64) -> bool {
    needle != 0 && value == needle as f64
}

/// Decodes a zigzag varint (`sint32`/`sint64`) back to its signed value.
fn zigzag(raw: u64) -> i128 {
    let magnitude = i128::from(raw >> 1);
    if raw & 1 == 0 {
        magnitude
    } else {
        -magnitude - 1
    }
}

/// Calls `visit` with the path and value of every field, depth first.
fn walk<'a>(fields: &'a [Field], path: &mut Vec<u32>, visit: &mut impl FnMut(&[u32], &'a Value)) {
    for field in fields {
        path.push(field.number);
        visit(path, &field.value);
        if let Value::Message(inner, _) = &field.value {
            walk(inner, path, visit);
        }
        path.pop();
    }
}

/// Joins a field path with dots.
fn path_string(path: &[u32]) -> String {
    path.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// Renders `fields` as an indented tree, one field per line.
pub(crate) struct Tree<'a>(pub(crate) &'a [Field]);

impl fmt::Display for Tree<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        render(f, self.0, 0)
    }
}

/// Writes `fields` at `indent` levels into `out`.
fn render(out: &mut impl fmt::Write, fields: &[Field], indent: usize) -> fmt::Result {
    let pad = "  ".repeat(indent);
    for field in fields {
        let number = field.number;
        match &field.value {
            Value::Varint(raw) => match i64::try_from(*raw) {
                Ok(_) => writeln!(out, "{pad}{number}: {raw}")?,
                // A negative `int64`/`int32` is sent as a huge unsigned value.
                Err(_) => writeln!(out, "{pad}{number}: {raw} (i64: {})", raw.cast_signed())?,
            },
            Value::Fixed64(raw) => {
                writeln!(out, "{pad}{number}: {raw} (f64: {})", f64::from_bits(*raw))?;
            }
            Value::Fixed32(raw) => {
                writeln!(out, "{pad}{number}: {raw} (f32: {})", f32::from_bits(*raw))?;
            }
            Value::Text(text) => writeln!(out, "{pad}{number}: {text:?}")?,
            Value::Packed(values) => {
                let list: Vec<String> = values.iter().map(u64::to_string).collect();
                writeln!(out, "{pad}{number}: [{}]", list.join(", "))?;
            }
            Value::Bytes(bytes) => writeln!(out, "{pad}{number}: <{}>", hex(bytes))?,
            Value::Message(inner, _) => {
                writeln!(out, "{pad}{number} {{")?;
                render(out, inner, indent + 1)?;
                writeln!(out, "{pad}}}")?;
            }
        }
    }
    Ok(())
}

/// Lowercase hex of `bytes`, space separated.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 3);
    for (index, byte) in bytes.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        // Writing to a String can't fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// Builds a nested message by hand:
    /// `{ 1: 150, 2: "type.ankama.com/abc", 3 { 4: 12345 } }`.
    fn sample() -> Vec<u8> {
        let mut bytes = vec![0x08, 0x96, 0x01]; // field 1, varint 150
        let name = b"type.ankama.com/abc";
        bytes.push(0x12); // field 2, length-delimited
        bytes.push(u8::try_from(name.len()).unwrap());
        bytes.extend_from_slice(name);
        // field 3, a message holding field 4 = 12345 (0xb9 0x60)
        bytes.extend_from_slice(&[0x1a, 0x03, 0x20, 0xb9, 0x60]);
        bytes
    }

    #[test]
    fn reads_varints() {
        assert_eq!(read_varint(&[0x01]), Some((1, 1)));
        assert_eq!(read_varint(&[0x96, 0x01]), Some((150, 2)));
        assert_eq!(read_varint(&[0x96]), None);
        assert_eq!(read_varint(&[]), None);
    }

    #[test]
    fn decodes_a_nested_message() {
        let fields = decode(&sample()).unwrap();
        assert_eq!(
            fields,
            vec![
                Field {
                    number: 1,
                    value: Value::Varint(150)
                },
                Field {
                    number: 2,
                    value: Value::Text("type.ankama.com/abc".into())
                },
                Field {
                    number: 3,
                    value: Value::Message(
                        vec![Field {
                            number: 4,
                            value: Value::Varint(12345)
                        }],
                        Some(vec![32, 12345])
                    ),
                },
            ]
        );
    }

    #[test]
    fn rejects_truncated_input() {
        let bytes = sample();
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
    }

    #[test]
    fn rejects_field_zero_and_groups() {
        assert_eq!(decode(&[0x00, 0x01]), None);
        assert_eq!(decode(&[0x0b]), None);
    }

    #[test]
    fn finds_numbers_by_path() {
        let fields = decode(&sample()).unwrap();
        // Field 3's bytes also read as the packed list [32, 12345].
        assert_eq!(
            find_number(&fields, 12345),
            vec!["3".to_string(), "3.4".to_string()]
        );
        assert_eq!(find_number(&fields, 150), vec!["1".to_string()]);
        assert_eq!(find_number(&fields, 7), Vec::<String>::new());
    }

    #[test]
    fn finds_zigzag_numbers() {
        // sint64 -1 is encoded as 1, and 75 as 150.
        let fields = vec![Field {
            number: 1,
            value: Value::Varint(150),
        }];
        assert_eq!(find_number(&fields, 75), vec!["1".to_string()]);
    }

    #[test]
    fn finds_numbers_in_packed_lists() {
        // Field 1, length 5: packed [999, 11662] (e7 07, 8e 5b).
        let fields = decode(&[0x0a, 0x04, 0xe7, 0x07, 0x8e, 0x5b]).unwrap();
        assert_eq!(
            fields,
            vec![Field {
                number: 1,
                value: Value::Packed(vec![999, 11662])
            }]
        );
        assert_eq!(find_number(&fields, 11662), vec!["1".to_string()]);
        assert_eq!(Tree(&fields).to_string(), "1: [999, 11662]\n");
    }

    #[test]
    fn finds_numbers_in_packed_lists_that_also_parse_as_messages() {
        // Packed [1000, 5]: e8 07 05 also reads as field 125 = 5.
        let fields = decode(&[0x0a, 0x03, 0xe8, 0x07, 0x05]).unwrap();
        assert_eq!(find_number(&fields, 1000), vec!["1".to_string()]);
    }

    #[test]
    fn finds_numbers_stored_as_doubles() {
        let fields = vec![Field {
            number: 2,
            value: Value::Fixed64(1222.0_f64.to_bits()),
        }];
        assert_eq!(find_number(&fields, 1222), vec!["2".to_string()]);
    }

    #[test]
    fn lists_texts() {
        let fields = decode(&sample()).unwrap();
        assert_eq!(texts(&fields), vec!["type.ankama.com/abc"]);
    }

    #[test]
    fn renders_a_tree() {
        let fields = decode(&sample()).unwrap();
        assert_eq!(
            Tree(&fields).to_string(),
            "1: 150\n2: \"type.ankama.com/abc\"\n3 {\n  4: 12345\n}\n"
        );
    }

    #[test]
    fn hex_is_space_separated() {
        assert_eq!(hex(&[0x0a, 0xff]), "0a ff");
    }
}
