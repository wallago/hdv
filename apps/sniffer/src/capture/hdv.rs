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
pub(super) const MIN_AVERAGES: usize = 100;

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
    let mut tables: Vec<_> = typed(fields)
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
        .collect();
    login_tables(fields, &mut tables);
    tables
}

/// Login captures show repeated field 1 rows. The enclosing name may change.
/// Require a whole table of distinct IDs, including rows with no price.
fn login_tables(fields: &[Field], tables: &mut Vec<Found<(u64, u64)>>) {
    if fields.len() >= MIN_AVERAGES
        && let Some(items) = login_rows(fields)
    {
        tables.push(Found {
            name: String::new(),
            items,
        });
        return;
    }
    for field in fields {
        if let Value::Message(inner, _) = &field.value {
            login_tables(inner, tables);
        }
    }
}

/// Ignore omitted or zero prices, but reject malformed or duplicate rows.
fn login_rows(fields: &[Field]) -> Option<Vec<(u64, u64)>> {
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for field in fields.iter().filter(|f| f.number == 1) {
        let Value::Message(row, _) = &field.value else {
            return None;
        };
        let id = varint(row, 1)?;
        if id == 0 || id > u64::from(u32::MAX) || !seen.insert(id) {
            return None;
        }
        let price = match row.len() {
            1 => continue,
            2 => varint(row, 3)?,
            _ => return None,
        };
        if price > u64::from(u32::MAX) {
            return None;
        }
        if price > 0 {
            items.push((id, price));
        }
    }
    (items.len() >= MIN_AVERAGES).then_some(items)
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
/// resource lists are decoded by shape (see [`price_entries`]). The known
/// equipment message also has repeated per-offer rows with explicit IDs.
pub(crate) fn prices(fields: &[Field], type_name: &str) -> Vec<Found<ItemPrices>> {
    typed(fields)
        .into_iter()
        .filter_map(|(name, body)| {
            let equipment = if name == "csrv" || name == type_name {
                equipment_price(body)
            } else {
                None
            };
            let items = equipment.map_or_else(|| price_entries(body), |item| vec![item]);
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
/// match, each item showing once, and bigger lots never costing less keep
/// other `{ id, [numbers] }` lists out. When the type
/// matches too, the larger number is the item id (types are a few hundred
/// at most).
fn price_entries(body: &[Field]) -> Vec<ItemPrices> {
    let named: Vec<u64> = varints(body).collect();
    if named.is_empty() {
        return Vec::new();
    }
    let entries = read_entries(body, &named);
    // A real resource list shows each item once, and a bigger lot never costs
    // less in total: anything else is another message that happens to look alike.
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

/// Decode the captured equipment shape: body field 3 is the item ID, and
/// each field 2 offer has a distinct listing ID (1), prices (2), type (3),
/// optional effects (4), and the same item ID (5). Equipment listings
/// carry four lot positions even when only the first one can be bought.
fn equipment_price(body: &[Field]) -> Option<ItemPrices> {
    let item = varint(body, 3).filter(|id| *id > 0)?;
    let mut listings = std::collections::BTreeSet::new();
    let mut kind = None;
    let mut lowest = None;
    for field in body.iter().filter(|field| field.number == 2) {
        let Value::Message(entry, _) = &field.value else {
            return None;
        };
        let listing = varint(entry, 1).filter(|id| *id > 0)?;
        let category = varint(entry, 3).filter(|id| (1..=1000).contains(id))?;
        if varint(entry, 5) != Some(item)
            || !listings.insert(listing)
            || kind.is_some_and(|previous| previous != category)
        {
            return None;
        }
        kind = Some(category);
        // Read the explicit price field, not packed interpretations of effects.
        let mut fields = entry.iter().filter(|field| field.number == 2);
        let prices = packed_reading(&fields.next()?.value)?;
        if fields.next().is_some() {
            return None;
        }
        let price = match prices.as_slice() {
            [price] | [price, 0, 0, 0] if *price > 0 => *price,
            _ => return None,
        };
        lowest = Some(lowest.map_or(price, |previous: u64| previous.min(price)));
    }
    Some(ItemPrices {
        item,
        kind,
        prices: vec![lowest?, 0, 0, 0],
    })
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
            let prices = price_list(entry)?;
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

/// The one list in an item `entry` that reads as its lot prices: one to four
/// numbers, bigger lots never cheaper.
///
/// Consumables also carry their effects as a small sub-message (`csrv` in
/// December 2026: `4 { 2: 210, 8: 110 }`), whose bytes can read as numbers
/// too. When several lists fit, a real sub-message is not the price list.
fn price_list(entry: &[Field]) -> Option<Vec<u64>> {
    let lists: Vec<(bool, Vec<u64>)> = entry
        .iter()
        .filter_map(|field| match &field.value {
            Value::Varint(_) => None,
            value => packed_reading(value).map(|list| (matches!(value, Value::Message(..)), list)),
        })
        .filter(|(_, list)| {
            let on_sale: Vec<u64> = list.iter().copied().filter(|p| *p > 0).collect();
            !list.is_empty()
                && list.len() <= LOTS.len()
                && on_sale.windows(2).all(|pair| pair[0] <= pair[1])
        })
        .collect();
    let mut fit: Vec<Vec<u64>> = match lists.as_slice() {
        [(_, only)] => return Some(only.clone()),
        _ => lists
            .into_iter()
            .filter(|(message, _)| !message)
            .map(|(_, list)| list)
            .collect(),
    };
    if fit.len() == 1 { fit.pop() } else { None }
}

/// One day of an item's price history: its average price that day, and how
/// many units sold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DayAverage {
    /// The item's id.
    pub(crate) item: u64,
    /// Noon UTC of that day, in milliseconds since the Unix epoch.
    pub(crate) day: i64,
    /// Average price per unit that day.
    pub(crate) price: u64,
    /// Units sold in the whole HDV that day, as the game's chart counts them.
    pub(crate) sold: u64,
}

/// Fewest days a list needs to pass for a price history.
const MIN_DAYS: usize = 2;

/// Reads every item price history inside `fields`.
///
/// Opening an item also sends its history (`ivo` in December 2026): one
/// sub-message per day, and others per hour, each
/// `{ 1: sold, 2: average price, 3: item, 4: "2026-11-09T23:29:22Z" }`.
/// The daily list is the longest one whose dates fall on distinct days, all
/// for the same item. In each entry the item is the last integer every entry
/// shares; of the two others, the first is the units sold and the second the
/// price.
pub(crate) fn history(fields: &[Field]) -> Vec<Found<DayAverage>> {
    typed(fields)
        .into_iter()
        .filter_map(|(name, body)| {
            let mut numbers: Vec<u32> = body.iter().map(|field| field.number).collect();
            numbers.sort_unstable();
            numbers.dedup();
            let items = numbers
                .into_iter()
                .filter_map(|number| daily(&messages(body, number).collect::<Vec<_>>()))
                .max_by_key(Vec::len)?;
            Some(Found {
                name: name.to_owned(),
                items,
            })
        })
        .collect()
}

/// One entry of a price history: when, units sold, average price.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    /// The entry's timestamp, in milliseconds since the Unix epoch.
    at: i64,
    /// Units sold.
    sold: u64,
    /// Average price per unit.
    price: u64,
}

/// Reads `entries` as one item's history list: the item they share, and
/// each entry. In each entry the item is the last integer every entry
/// shares; of the two others, the first is the units sold and the second
/// the price.
fn entries(entries: &[&[Field]]) -> Option<(u64, Vec<Entry>)> {
    let first: Vec<u64> = varints(entries.first()?).collect();
    // The item comes last: sold counts can match across a short list too.
    let item = first
        .iter()
        .copied()
        .rfind(|n| entries.iter().all(|entry| varints(entry).any(|m| m == *n)))?;
    let mut read = Vec::with_capacity(entries.len());
    for entry in entries {
        let mut numbers: Vec<u64> = varints(entry).collect();
        if numbers.len() != 3 {
            return None;
        }
        let at = numbers.iter().rposition(|n| *n == item)?;
        numbers.remove(at);
        let (&sold, &price) = (numbers.first()?, numbers.get(1)?);
        let at = entry.iter().find_map(|field| match &field.value {
            Value::Text(text) => utc_millis(text),
            _ => None,
        })?;
        read.push(Entry { at, sold, price });
    }
    Some((item, read))
}

/// Whether `values` are all different.
fn distinct(mut values: Vec<i64>) -> bool {
    let len = values.len();
    values.sort_unstable();
    values.dedup();
    values.len() == len
}

/// Reads `list` as one item's daily history, if it is one.
fn daily(list: &[&[Field]]) -> Option<Vec<DayAverage>> {
    if list.len() < MIN_DAYS {
        return None;
    }
    let (item, read) = entries(list)?;
    let days: Vec<DayAverage> = read
        .iter()
        .map(|entry| DayAverage {
            item,
            day: entry.at.div_euclid(DAY) * DAY + DAY / 2,
            price: entry.price,
            sold: entry.sold,
        })
        .collect();
    distinct(days.iter().map(|day| day.day).collect()).then_some(days)
}

/// One hour of an item's sales, from its price chart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HourSales {
    /// The item's id.
    pub(crate) item: u64,
    /// Start of that hour, in milliseconds since the Unix epoch.
    pub(crate) hour: i64,
    /// Average price per unit that hour.
    pub(crate) price: u64,
    /// Units sold that hour in the whole HDV.
    pub(crate) sold: u64,
}

/// Milliseconds in an hour.
const HOUR: i64 = 3_600_000;

/// Milliseconds in a day.
const DAY: i64 = 24 * HOUR;

/// Longest span an hourly list covers: a day, with some slack.
const MAX_HOURS_SPAN: i64 = 26 * HOUR;

/// Reads the hourly sales of every item price history inside `fields`.
///
/// Next to the daily list, the chart sends one entry per hour with sales
/// over about the last day, shaped like the daily ones. It is the longest
/// other list of at least two entries that fall in distinct hours within a
/// day. (A single entry, the 7-day total, comes first.)
pub(crate) fn hourly(fields: &[Field]) -> Vec<Found<HourSales>> {
    typed(fields)
        .into_iter()
        .filter_map(|(name, body)| {
            let mut numbers: Vec<u32> = body.iter().map(|field| field.number).collect();
            numbers.sort_unstable();
            numbers.dedup();
            let lists: Vec<Vec<&[Field]>> = numbers
                .into_iter()
                .map(|number| messages(body, number).collect())
                .collect();
            // The daily list, as `history` picks it.
            let days = lists
                .iter()
                .enumerate()
                .filter_map(|(index, list)| daily(list).map(|read| (index, read.len())))
                .max_by_key(|(_, len)| *len)
                .map(|(index, _)| index);
            let items = lists
                .iter()
                .enumerate()
                .filter(|(index, list)| list.len() >= 2 && Some(*index) != days)
                .filter_map(|(_, list)| hours(list))
                .max_by_key(Vec::len)?;
            Some(Found {
                name: name.to_owned(),
                items,
            })
        })
        .collect()
}

/// Reads `list` as one item's hourly sales, if it is that.
fn hours(list: &[&[Field]]) -> Option<Vec<HourSales>> {
    let (item, read) = entries(list)?;
    let earliest = read.iter().map(|entry| entry.at).min()?;
    let latest = read.iter().map(|entry| entry.at).max()?;
    if latest - earliest > MAX_HOURS_SPAN {
        return None;
    }
    let hours: Vec<HourSales> = read
        .iter()
        .map(|entry| HourSales {
            item,
            hour: entry.at.div_euclid(HOUR) * HOUR,
            price: entry.price,
            sold: entry.sold,
        })
        .collect();
    distinct(hours.iter().map(|hour| hour.hour).collect()).then_some(hours)
}

/// `text` (`2026-11-09T23:29:22.68Z`, UTC) in milliseconds since the Unix
/// epoch, to the second.
fn utc_millis(text: &str) -> Option<i64> {
    let date = text.get(..10)?;
    if text.as_bytes().get(10) != Some(&b'T') {
        return None;
    }
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut time = text.get(11..19)?.split(':');
    let hours: i64 = time.next()?.parse().ok()?;
    let minutes: i64 = time.next()?.parse().ok()?;
    let seconds: i64 = time.next()?.parse().ok()?;
    if !(0..24).contains(&hours) || !(0..60).contains(&minutes) || !(0..61).contains(&seconds) {
        return None;
    }
    // Days since 1970-01-01, from Howard Hinnant's `days_from_civil`.
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let year_of_era = shifted - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(days * DAY + ((hours * 60 + minutes) * 60 + seconds) * 1000)
}

/// Noon UTC of the day of `text`, in milliseconds since the Unix epoch.
#[cfg(test)]
fn utc_noon(text: &str) -> Option<i64> {
    utc_millis(text).map(|at| at.div_euclid(DAY) * DAY + DAY / 2)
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
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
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

    /// A consumable's `csrv` entry from the December 21 capture (Pain de
    /// Frostiz): its effects sit next to the prices.
    #[test]
    fn reads_consumable_prices_next_to_their_effects() {
        let listed: Vec<u8> = [3990, 25488, 209_974, 2_099_999]
            .into_iter()
            .flat_map(varint_bytes)
            .collect();
        let effects = [int_field(2, 210), int_field(8, 110)].concat();
        let entry = [
            int_field(1, 39989),
            bytes_field(2, &listed),
            int_field(3, 33),
            bytes_field(4, &effects),
            int_field(5, 11503),
        ]
        .concat();
        let body = [
            int_field(1, 33),
            bytes_field(2, &entry),
            int_field(3, 11503),
        ]
        .concat();
        let any = [
            bytes_field(1, b"type.ankama.com/csrv"),
            bytes_field(2, &body),
        ]
        .concat();
        let fields = decode(&bytes_field(3, &bytes_field(1, &any))).unwrap();
        assert_eq!(
            prices(&fields, "kjo"),
            vec![Found {
                name: "csrv".to_owned(),
                items: vec![ItemPrices {
                    item: 11503,
                    kind: Some(33),
                    prices: vec![3990, 25488, 209_974, 2_099_999]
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

    /// One offer with the captured equipment fields, including packed effects.
    fn equipment_offer(listing: u64, item: u64, prices: &[u64]) -> Vec<u8> {
        let packed: Vec<u8> = prices.iter().copied().flat_map(varint_bytes).collect();
        let effect = [int_field(2, 137), int_field(8, 174)].concat();
        [
            int_field(1, listing),
            bytes_field(2, &packed),
            int_field(3, 1),
            bytes_field(4, &effect),
            int_field(5, item),
        ]
        .concat()
    }

    /// Build a typed price response with repeated offers.
    fn equipment_response(item: u64, offers: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        for offer in offers {
            body.extend(bytes_field(2, offer));
        }
        body.extend(int_field(3, item));
        [
            bytes_field(1, b"type.ankama.com/csrv"),
            bytes_field(2, &body),
        ]
        .concat()
    }

    #[test]
    fn keeps_only_the_cheapest_confirmed_equipment_offer() {
        let data = equipment_response(
            10155,
            &[
                equipment_offer(127_301, 10155, &[65000, 0, 0, 0]),
                equipment_offer(127_302, 10155, &[60000, 0, 0, 0]),
                equipment_offer(346_129, 10155, &[60000, 0, 0, 0]),
            ],
        );
        assert_eq!(
            prices(&decode(&data).unwrap(), "csrv"),
            vec![Found {
                name: "csrv".to_owned(),
                items: vec![ItemPrices {
                    item: 10155,
                    kind: Some(1),
                    prices: vec![60000, 0, 0, 0]
                }]
            }]
        );
    }

    #[test]
    fn does_not_reduce_multi_lot_or_unrelated_entries_to_equipment() {
        for offers in [
            [
                equipment_offer(100, 10155, &[60000, 0, 0, 0]),
                equipment_offer(101, 10155, &[70000, 700_000, 0, 0]),
            ],
            [
                equipment_offer(100, 10155, &[60000, 0, 0, 0]),
                equipment_offer(101, 10156, &[70000, 0, 0, 0]),
            ],
            [
                equipment_offer(100, 10155, &[60000, 0, 0, 0]),
                equipment_offer(100, 10155, &[70000, 0, 0, 0]),
            ],
        ] {
            let body = [
                bytes_field(2, &offers[0]),
                bytes_field(2, &offers[1]),
                int_field(3, 10155),
            ]
            .concat();
            assert!(equipment_price(&decode(&body).unwrap()).is_none());
        }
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

    /// An `ivo` price history: today so far, two days, two hours.
    fn captured_ivo() -> Vec<u8> {
        let entry = |field, sold, price, date: &[u8]| {
            bytes_field(
                field,
                &[
                    int_field(1, sold),
                    int_field(2, price),
                    int_field(3, 16211),
                    bytes_field(4, date),
                ]
                .concat(),
            )
        };
        let body = [
            entry(1, 384, 9503, b"2026-12-09T10:06:02.997824360Z"),
            entry(2, 917, 7299, b"2026-11-09T23:29:22.687989Z"),
            entry(2, 194, 9898, b"2026-12-08T22:47:30.525532571Z"),
            entry(3, 7, 9983, b"2026-12-08T15:41:51.694254960Z"),
            entry(3, 40, 9993, b"2026-12-08T16:37:47.494780831Z"),
        ]
        .concat();
        let any = [
            bytes_field(1, b"type.ankama.com/ivo"),
            bytes_field(2, &body),
        ]
        .concat();
        bytes_field(3, &bytes_field(1, &any))
    }

    #[test]
    fn reads_the_daily_price_history() {
        let fields = decode(&captured_ivo()).unwrap();
        assert_eq!(
            history(&fields),
            vec![Found {
                name: "ivo".to_owned(),
                items: vec![
                    DayAverage {
                        item: 16211,
                        day: utc_noon("2026-11-09T00:00:00Z").unwrap(),
                        price: 7299,
                        sold: 917
                    },
                    DayAverage {
                        item: 16211,
                        day: utc_noon("2026-12-08T00:00:00Z").unwrap(),
                        price: 9898,
                        sold: 194
                    },
                ]
            }]
        );
    }

    #[test]
    fn reads_the_hourly_sales() {
        let fields = decode(&captured_ivo()).unwrap();
        assert_eq!(
            hourly(&fields),
            vec![Found {
                name: "ivo".to_owned(),
                items: vec![
                    HourSales {
                        item: 16211,
                        hour: utc_millis("2026-12-08T15:00:00Z").unwrap(),
                        price: 9983,
                        sold: 7
                    },
                    HourSales {
                        item: 16211,
                        hour: utc_millis("2026-12-08T16:00:00Z").unwrap(),
                        price: 9993,
                        sold: 40
                    },
                ]
            }]
        );
    }

    #[test]
    fn reads_timestamps_to_the_second() {
        assert_eq!(utc_millis("1970-01-02T01:02:03.5Z"), Some(DAY + 3_723_000));
        assert_eq!(utc_millis("2026-12-08"), None);
    }

    #[test]
    fn finds_no_history_in_prices() {
        assert_eq!(history(&decode(&captured_kjo()).unwrap()), Vec::new());
        assert_eq!(history(&decode(&captured()).unwrap()), Vec::new());
    }

    #[test]
    fn dates_are_noon_utc() {
        assert_eq!(utc_noon("1970-01-01T00:00:00Z"), Some(43_200_000));
        // 2026-12-09T12:00:00Z
        assert_eq!(utc_noon("2026-12-09T10:06:02.99Z"), Some(1_796_817_600_000));
        assert_eq!(utc_noon("2026-02-29"), None);
        assert_eq!(utc_noon("not a date at all"), None);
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
    fn login_prices_match_the_market_and_require_a_table() {
        let mut rows = vec![
            0x0a, 5, 8, 0x91, 0x6b, 0x18, 11, 0x0a, 5, 8, 0x92, 0x6b, 0x18, 8, 0x0a, 6, 8, 0x93,
            0x6b, 0x18, 0xea, 1, 0x0a, 4, 8, 0xfd, 0xad, 1,
        ];
        assert_eq!(averages(&decode(&rows).unwrap(), "isr"), Vec::new());
        for id in 1..=97 {
            rows.extend(bytes_field(
                1,
                &[int_field(1, id), int_field(3, 10)].concat(),
            ));
        }
        let fields = decode(&bytes_field(2, &rows)).unwrap();
        let tables = averages(&fields, "isr");
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].items.len(), 100);
        assert_eq!(
            &tables[0].items[..3],
            &[(13713, 11), (13714, 8), (13715, 234)]
        );
        rows.extend_from_within(..7);
        assert_eq!(averages(&decode(&rows).unwrap(), "isr"), Vec::new());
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
