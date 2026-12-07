//! Reading auction house (HDV) prices out of a decoded message.
//!
//! When you open an item in the HDV, the server answers with a message
//! (`jzs` in the game version this was found on) shaped like:
//!
//! ```text
//! 1: "type.ankama.com/jzs"
//! 2 {
//!   1 {                                   one per item shown
//!     1: 16487                            item id
//!     2: [999, 11662, 167659, 1999999]    cheapest price per lot (×1, ×10, ×100, ×1000)
//!     3: 70859                            not known yet
//!     4: 38                               item type (38 is Bois)
//!   }
//! }
//! ```
//!
//! Ankama renames messages with game updates, so the type name comes from the
//! config, and `--find` is how to find the new one.

use super::{
    TYPE_PREFIX,
    proto::{Field, Value, packed_reading},
};

/// Lot sizes, in the order the prices come in.
const LOTS: [u64; 4] = [1, 10, 100, 1000];

/// The cheapest prices of one item, as the HDV shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ItemPrices {
    /// The item's id in the game data.
    pub(crate) item: u64,
    /// The item's type (category), if sent.
    pub(crate) kind: Option<u64>,
    /// Cheapest price per lot size; `0` means none on sale.
    pub(crate) prices: Vec<u64>,
}

impl std::fmt::Display for ItemPrices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "item {}", self.item)?;
        if let Some(kind) = self.kind {
            write!(f, " (type {kind})")?;
        }
        f.write_str(":")?;
        for (index, price) in self.prices.iter().enumerate() {
            let lot = LOTS
                .get(index)
                .map_or_else(|| "?".to_owned(), u64::to_string);
            if *price == 0 {
                write!(f, "  x{lot} -")?;
            } else {
                write!(f, "  x{lot} {}", thousands(*price))?;
            }
        }
        Ok(())
    }
}

/// Finds every price message of type `type_name` inside `fields`, at any
/// depth, and reads the items it lists.
pub(crate) fn prices(fields: &[Field], type_name: &str) -> Vec<ItemPrices> {
    let full = format!("{TYPE_PREFIX}{type_name}");
    let mut found = Vec::new();
    visit(fields, &full, &mut found);
    found
}

/// Looks for `{ 1: "<full>", 2 { … } }` in `fields` and below.
fn visit(fields: &[Field], full: &str, found: &mut Vec<ItemPrices>) {
    let is_ours = fields.iter().any(|field| {
        field.number == 1 && matches!(&field.value, Value::Text(text) if text == full)
    });
    if is_ours {
        for body in messages(fields, 2) {
            found.extend(messages(body, 1).filter_map(item));
        }
        return;
    }
    for field in fields {
        if let Value::Message(inner, _) = &field.value {
            visit(inner, full, found);
        }
    }
}

/// Reads one item entry: `{ 1: item, 2: [prices], 4: type }`.
fn item(fields: &[Field]) -> Option<ItemPrices> {
    let item = varint(fields, 1)?;
    let prices = fields
        .iter()
        .find(|field| field.number == 2)
        .and_then(|field| packed_reading(&field.value))?;
    Some(ItemPrices {
        item,
        kind: varint(fields, 4),
        prices,
    })
}

/// The sub-messages held in field `number`.
fn messages(fields: &[Field], number: u32) -> impl Iterator<Item = &[Field]> {
    fields
        .iter()
        .filter(move |field| field.number == number)
        .filter_map(|field| match &field.value {
            Value::Message(inner, _) => Some(inner.as_slice()),
            _ => None,
        })
}

/// The first integer in field `number`.
fn varint(fields: &[Field], number: u32) -> Option<u64> {
    fields
        .iter()
        .find(|field| field.number == number)
        .and_then(|field| match field.value {
            Value::Varint(value) => Some(value),
            _ => None,
        })
}

/// `1234567` as `1 234 567`, the way the game shows kamas.
fn thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(' ');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::capture::proto::decode;

    /// Protobuf varint of `n`.
    fn varint_bytes(mut n: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = u8::try_from(n & 0x7f).unwrap();
            n >>= 7;
            if n == 0 {
                out.push(byte);
                return out;
            }
            out.push(byte | 0x80);
        }
    }

    /// A length-delimited field.
    fn bytes_field(number: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![number << 3 | 2];
        out.extend(varint_bytes(body.len() as u64));
        out.extend_from_slice(body);
        out
    }

    /// An integer field.
    fn int_field(number: u8, value: u64) -> Vec<u8> {
        let mut out = vec![number << 3];
        out.extend(varint_bytes(value));
        out
    }

    /// The `jzs` message from the first real capture, in its envelope.
    fn captured() -> Vec<u8> {
        let prices: Vec<u8> = [999, 11662, 167_659, 1_999_999]
            .into_iter()
            .flat_map(varint_bytes)
            .collect();
        let entry = [
            int_field(1, 16487),
            bytes_field(2, &prices),
            int_field(3, 70859),
            int_field(4, 38),
        ]
        .concat();
        let body = [
            bytes_field(1, &entry),
            int_field(2, 38),
            int_field(3, 16487),
        ]
        .concat();
        let any = [
            bytes_field(1, b"type.ankama.com/jzs"),
            bytes_field(2, &body),
        ]
        .concat();
        bytes_field(3, &bytes_field(1, &any))
    }

    #[test]
    fn reads_the_captured_prices() {
        let fields = decode(&captured()).unwrap();
        assert_eq!(
            prices(&fields, "jzs"),
            vec![ItemPrices {
                item: 16487,
                kind: Some(38),
                prices: vec![999, 11662, 167_659, 1_999_999]
            }]
        );
    }

    #[test]
    fn ignores_other_types() {
        let fields = decode(&captured()).unwrap();
        assert_eq!(prices(&fields, "abc"), Vec::new());
    }

    #[test]
    fn displays_like_the_game() {
        let line = ItemPrices {
            item: 16487,
            kind: Some(38),
            prices: vec![999, 11662, 0],
        };
        assert_eq!(
            line.to_string(),
            "item 16487 (type 38):  x1 999  x10 11 662  x100 -"
        );
    }

    #[test]
    fn groups_thousands() {
        assert_eq!(thousands(7), "7");
        assert_eq!(thousands(1000), "1 000");
        assert_eq!(thousands(1_999_999), "1 999 999");
    }
}
