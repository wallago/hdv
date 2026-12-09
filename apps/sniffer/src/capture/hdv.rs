//! Reading auction house (HDV) prices out of a decoded message.
//!
//! When you open an item in the HDV, the server answers with a message
//! (`kjo` in December 2026, `jzs` before) shaped like:
//!
//! ```text
//! 1: "type.ankama.com/kjo"
//! 2 {
//!   1: 108                                item type (108 is Bud)
//!   2 {                                   one per item shown
//!     1: 63436                            not known yet
//!     2: [9985, 100000, 0, 0]             cheapest price per lot (×1, ×10, ×100, ×1000)
//!     3: 108                              item type
//!     5: 16211                            item id
//!   }
//!   3: 16211                              item id
//! }
//! ```
//!
//! Game updates rename messages *and* renumber their fields (`jzs` had the
//! entries in field 1 and the item id in entry field 1), so prices are found
//! by shape, not by name or number; the sniffer says which name they came in.
//! `--find` is the way to dig further if the shape changes too.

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

/// Finds every price list inside `fields`, at any depth, and reads the
/// items it lists.
///
/// Ankama renames messages and renumbers their fields with game updates, so
/// this goes by shape alone (see [`price_entries`]); `type_name` is only the
/// name expected, to report a rename.
pub(crate) fn prices(fields: &[Field], _type_name: &str) -> Vec<Found<ItemPrices>> {
    typed(fields)
        .into_iter()
        .filter_map(|(name, body)| {
            let items = price_entries(body);
            (!items.is_empty()).then(|| Found {
                name: name.to_owned(),
                items,
            })
        })
        .collect()
}

/// Reads the item entries of a price list `body`, whatever its field
/// numbers.
///
/// The body names the item shown, and its type, as plain integers next to
/// one sub-message per item. An entry is a sub-message with exactly one list
/// of one to four prices, and holding the item id the body names: that
/// match, each item showing once, and bigger lots never costing less, keep
/// other `{ id, [numbers] }` lists out. When the type
/// matches too, the larger number is the item id (types are a few hundred
/// at most).
fn price_entries(body: &[Field]) -> Vec<ItemPrices> {
    let named: Vec<u64> = varints(body).collect();
    if named.is_empty() {
        return Vec::new();
    }
    let entries = read_entries(body, &named);
    // A real list shows each item once, and a bigger lot never costs less in
    // total: anything else is another message that happens to look alike.
    let mut items: Vec<u64> = entries.iter().map(|entry| entry.item).collect();
    items.sort_unstable();
    items.dedup();
    let plausible = items.len() == entries.len()
        && entries.iter().all(|entry| {
            let on_sale: Vec<u64> = entry.prices.iter().copied().filter(|p| *p > 0).collect();
            on_sale.windows(2).all(|pair| pair[0] <= pair[1])
        });
    if plausible { entries } else { Vec::new() }
}

/// The entries of `body` that look like an item's prices, the item being
/// one of the `named` integers.
fn read_entries(body: &[Field], named: &[u64]) -> Vec<ItemPrices> {
    body.iter()
        .filter_map(|field| match &field.value {
            Value::Message(entry, _) => Some(entry.as_slice()),
            _ => None,
        })
        .filter_map(|entry| {
            let mut lists = entry.iter().filter_map(|field| match field.value {
                Value::Varint(_) => None,
                _ => packed_reading(&field.value),
            });
            let prices = lists.next()?;
            if lists.next().is_some() || prices.is_empty() || prices.len() > LOTS.len() {
                return None;
            }
            let mut matched: Vec<u64> = varints(entry).filter(|n| named.contains(n)).collect();
            matched.sort_unstable();
            matched.dedup();
            let item = *matched.last()?;
            let kind = matched
                .len()
                .checked_sub(2)
                .and_then(|i| matched.get(i))
                .copied();
            Some(ItemPrices { item, kind, prices })
        })
        .collect()
}

/// Every plain integer directly in `fields`.
fn varints(fields: &[Field]) -> impl Iterator<Item = u64> + '_ {
    fields.iter().filter_map(|field| match field.value {
        Value::Varint(value) => Some(value),
        _ => None,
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

    /// The `kjo` message from the December 2026 capture: renamed, and its
    /// fields renumbered.
    fn captured_kjo() -> Vec<u8> {
        let prices: Vec<u8> = [9985, 100_000, 0, 0]
            .into_iter()
            .flat_map(varint_bytes)
            .collect();
        let entry = [
            int_field(1, 63436),
            bytes_field(2, &prices),
            int_field(3, 108),
            int_field(5, 16211),
        ]
        .concat();
        let body = [
            int_field(1, 108),
            bytes_field(2, &entry),
            int_field(3, 16211),
        ]
        .concat();
        let any = [
            bytes_field(1, b"type.ankama.com/kjo"),
            bytes_field(2, &body),
        ]
        .concat();
        bytes_field(3, &bytes_field(1, &any))
    }

    #[test]
    fn reads_renumbered_prices() {
        let fields = decode(&captured_kjo()).unwrap();
        assert_eq!(
            prices(&fields, "jzs"),
            vec![Found {
                name: "kjo".to_owned(),
                items: vec![ItemPrices {
                    item: 16211,
                    kind: Some(108),
                    prices: vec![9985, 100_000, 0, 0]
                }]
            }]
        );
    }

    /// One entry of `jrj`, which isn't a price list but looked like one.
    fn jrj_entry(prices: &[u64]) -> Vec<u8> {
        let packed: Vec<u8> = prices.iter().copied().flat_map(varint_bytes).collect();
        [int_field(1, 1), bytes_field(2, &packed)].concat()
    }

    #[test]
    fn ignores_lists_repeating_an_item() {
        let body = [
            int_field(1, 1),
            bytes_field(2, &jrj_entry(&[24, 355, 3200, 8759])),
            bytes_field(2, &jrj_entry(&[24, 157, 3200, 8755])),
        ]
        .concat();
        let any = [
            bytes_field(1, b"type.ankama.com/jrj"),
            bytes_field(2, &body),
        ]
        .concat();
        assert_eq!(prices(&decode(&any).unwrap(), "kjo"), Vec::new());
    }

    #[test]
    fn ignores_lots_cheaper_than_smaller_ones() {
        let body = [
            int_field(1, 1),
            bytes_field(2, &jrj_entry(&[24, 355, 32, 8759])),
        ]
        .concat();
        let any = [
            bytes_field(1, b"type.ankama.com/jrj"),
            bytes_field(2, &body),
        ]
        .concat();
        assert_eq!(prices(&decode(&any).unwrap(), "kjo"), Vec::new());
    }

    #[test]
    fn ignores_price_history() {
        // `ivo`: one sub-message per day, `{ sold, price, item, "date" }`.
        let day = |price| {
            [
                int_field(1, 384),
                int_field(2, price),
                int_field(3, 16211),
                bytes_field(4, b"2026-12-09T10:06:02.997824360Z"),
            ]
            .concat()
        };
        let body = [bytes_field(1, &day(9503)), bytes_field(2, &day(7299))].concat();
        let any = [
            bytes_field(1, b"type.ankama.com/ivo"),
            bytes_field(2, &body),
        ]
        .concat();
        let fields = decode(&any).unwrap();
        assert_eq!(prices(&fields, "kjo"), Vec::new());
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
