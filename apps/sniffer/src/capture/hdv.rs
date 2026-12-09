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
//! Ankama renames messages with game updates. The type name in the config is
//! read first, but any message with the same shape is read too, and the
//! sniffer says which name it came in; `--find` is the way to dig further if
//! the shape changes as well.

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

/// Fewest entries a message needs to pass for the average price table when
/// it's recognised by shape only. The real table lists thousands of items.
const MIN_AVERAGES: usize = 100;

/// What one message held, and which type it came in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Found<T> {
    /// Short type name of the message (`jzs`), without the prefix.
    pub(crate) name: String,
    /// What was read from it.
    pub(crate) items: Vec<T>,
}

/// Reads every average price table inside `fields`, as `(item id, average
/// price)` pairs.
///
/// The table is `{ 1: "type.ankama.com/isr", 2 { 3 { 1: item, 2: price } … } }`
/// and holds every item that has an average price. A message of type
/// `type_name` is read as one; so is any other whose body has that shape
/// with at least [`MIN_AVERAGES`] entries, since Ankama renames messages
/// with game updates.
pub(crate) fn averages(fields: &[Field], type_name: &str) -> Vec<Found<(u64, u64)>> {
    typed(fields)
        .into_iter()
        .filter_map(|(name, body)| {
            let entries: Vec<_> = body.iter().filter(|field| field.number == 3).collect();
            let items: Vec<(u64, u64)> = entries
                .iter()
                .filter_map(|field| match &field.value {
                    Value::Message(entry, _) => Some((varint(entry, 1)?, varint(entry, 2)?)),
                    _ => None,
                })
                .collect();
            let by_shape = items.len() >= MIN_AVERAGES && items.len() == entries.len();
            (!items.is_empty() && (name == type_name || by_shape)).then(|| Found {
                name: name.to_owned(),
                items,
            })
        })
        .collect()
}

/// Every typed message inside `fields`, at any depth, as its short type
/// name and its body (field 2).
fn typed(fields: &[Field]) -> Vec<(&str, &[Field])> {
    let mut found = Vec::new();
    let name = fields.iter().find_map(|field| match &field.value {
        Value::Text(text) if field.number == 1 => text.strip_prefix(TYPE_PREFIX),
        _ => None,
    });
    if let Some(name) = name {
        found.extend(messages(fields, 2).map(|body| (name, body)));
    }
    for field in fields {
        if let Value::Message(inner, _) = &field.value {
            found.extend(typed(inner));
        }
    }
    found
}

/// Finds every price message inside `fields`, at any depth, and reads the
/// items it lists.
///
/// A message of type `type_name` is read; so is any other that has the
/// price message's shape (see [`looks_like_prices`]), since Ankama renames
/// messages with game updates.
pub(crate) fn prices(fields: &[Field], type_name: &str) -> Vec<Found<ItemPrices>> {
    typed(fields)
        .into_iter()
        .filter(|(name, body)| *name == type_name || looks_like_prices(body))
        .filter_map(|(name, body)| {
            let items: Vec<_> = messages(body, 1).filter_map(item).collect();
            (!items.is_empty()).then(|| Found {
                name: name.to_owned(),
                items,
            })
        })
        .collect()
}

/// Whether `body` is shaped like the price message: every field 1 is an
/// item entry with one to four prices, and field 3 names one of those items.
///
/// The field 3 check keeps out other lists of `{ id, [numbers] }` that
/// happen to look alike.
fn looks_like_prices(body: &[Field]) -> bool {
    let Some(shown) = varint(body, 3) else {
        return false;
    };
    let mut entries = 0;
    let mut names_shown = false;
    for field in body.iter().filter(|field| field.number == 1) {
        let Value::Message(entry, _) = &field.value else {
            return false;
        };
        let Some(read) = item(entry) else {
            return false;
        };
        if read.prices.is_empty() || read.prices.len() > LOTS.len() {
            return false;
        }
        entries += 1;
        names_shown |= read.item == shown;
    }
    entries > 0 && names_shown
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
            vec![Found {
                name: "jzs".to_owned(),
                items: vec![ItemPrices {
                    item: 16487,
                    kind: Some(38),
                    prices: vec![999, 11662, 167_659, 1_999_999]
                }]
            }]
        );
    }

    #[test]
    fn reads_the_average_price_table() {
        let entry =
            |item, price| bytes_field(3, &[int_field(1, item), int_field(2, price)].concat());
        let body = [entry(16487, 1222), entry(303, 307)].concat();
        let any = [
            bytes_field(1, b"type.ankama.com/isr"),
            bytes_field(2, &body),
        ]
        .concat();
        let fields = decode(&bytes_field(3, &bytes_field(1, &any))).unwrap();
        assert_eq!(
            averages(&fields, "isr"),
            vec![Found {
                name: "isr".to_owned(),
                items: vec![(16487, 1222), (303, 307)]
            }]
        );
        // Two entries are too few to be trusted by shape alone.
        assert_eq!(averages(&fields, "jzs"), Vec::new());
    }

    #[test]
    fn reads_renamed_prices_by_shape() {
        let fields = decode(&captured()).unwrap();
        let found = prices(&fields, "khv");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "jzs");
        assert_eq!(found[0].items[0].item, 16487);
    }

    #[test]
    fn ignores_lookalikes_that_name_no_listed_item() {
        let entry = [int_field(1, 5), bytes_field(2, &[1, 2])].concat();
        let body = [bytes_field(1, &entry), int_field(3, 6)].concat();
        let any = [
            bytes_field(1, b"type.ankama.com/abc"),
            bytes_field(2, &body),
        ]
        .concat();
        let fields = decode(&any).unwrap();
        assert_eq!(prices(&fields, "jzs"), Vec::new());
    }

    #[test]
    fn reads_a_renamed_average_table_by_shape() {
        let body: Vec<u8> = (0..MIN_AVERAGES as u64)
            .flat_map(|item| bytes_field(3, &[int_field(1, item + 1), int_field(2, 10)].concat()))
            .collect();
        let any = [
            bytes_field(1, b"type.ankama.com/xyz"),
            bytes_field(2, &body),
        ]
        .concat();
        let fields = decode(&any).unwrap();
        let found = averages(&fields, "isr");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "xyz");
        assert_eq!(found[0].items.len(), MIN_AVERAGES);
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
