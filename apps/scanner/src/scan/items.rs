//! Recognises the visible item cards inside the HDV results pane.

use serde::Serialize;

use crate::{
    prelude::*,
    scan::{
        capture,
        hdv::{Rect, Screenshot, TitleAnchor, compare_masks, luminance, normalize, title_seam},
        ocr,
        types::OcrLine,
    },
};

/// One visible result card.
#[derive(Debug, Serialize)]
pub(crate) struct ItemRow {
    /// Recognised item name.
    pub name: String,
    /// Recognised category beneath the name.
    pub category: String,
    /// Card band in screenshot pixels.
    pub bounds: Rect,
    /// Center of the chart icon, when detected in the opened item details.
    pub chart_button: Option<(u32, u32)>,
    /// Whether the chart was opened and closed.
    pub chart_visited: bool,
    /// How the name was obtained.
    #[serde(skip)]
    pub(crate) reading: Reading,
    /// Shape of the text, to tell apart items read under the same name.
    #[serde(skip)]
    pub(crate) ink: Ink,
}

/// Where the name of a card comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reading {
    /// Read by OCR on this page.
    Ocr,
    /// Recognised by its pixels from the previous page.
    Reused,
    /// Visible, but OCR found no name and category.
    Unreadable,
}

/// Bright text pixels of a card, one row after another. Unlike raw pixels,
/// they stay the same when the card is highlighted.
#[derive(Clone, Debug)]
pub(crate) struct Ink(Vec<Vec<bool>>);

impl Ink {
    /// Keep the pixels bright enough to belong to a name.
    pub(crate) fn new(pixels: &[Vec<u8>]) -> Self {
        Self(
            pixels
                .iter()
                .map(|row| row.iter().map(|&value| value >= 115).collect())
                .collect(),
        )
    }

    /// Number of text pixels.
    fn count(&self) -> usize {
        self.0.iter().flatten().filter(|&&ink| ink).count()
    }

    /// Whether both cards show the same text, allowing small rendering changes.
    pub(crate) fn same(&self, other: &Self) -> bool {
        let differences = |upper: &[Vec<bool>], lower: &[Vec<bool>]| {
            upper
                .iter()
                .zip(lower)
                .flat_map(|(a, b)| a.iter().zip(b))
                .filter(|(a, b)| a != b)
                .count()
        };
        let allowed = self.count().max(other.count()) / 8;
        (0..=CARD_SHIFT).any(|shift| {
            let (Some(a), Some(b)) = (self.0.get(shift..), other.0.get(shift..)) else {
                return false;
            };
            differences(a, &other.0) <= allowed || differences(&self.0, b) <= allowed
        })
    }
}

/// Captures the results column containing item icons and names.
pub(crate) fn page_pixels(image: &Screenshot, region: Rect) -> Result<Vec<u8>> {
    let width = region.right - region.left;
    image.grayscale_crop(Rect {
        left: region.left + width / 16,
        right: region.left + width / 2,
        ..region
    })
}

/// Whether the scrollbar beside the cards is clearly above the end of its track.
/// Gives `None` without a recognised scrollbar: short lists do not have one.
pub(crate) fn more_below(image: &Screenshot, region: Rect) -> Option<bool> {
    let is_thumb = |x, y| {
        let [red, green, blue] = image.pixel(x, y);
        (120..=190).contains(&red)
            && red.abs_diff(blue) <= 12
            && (10..=35).contains(&red.min(blue).saturating_sub(green))
    };
    let gutter = region.right - (region.right - region.left) / 16..region.right.saturating_sub(2);
    let mut thumb: Option<(u32, u32)> = None;
    for x in gutter {
        let mut top = None;
        for y in region.top..region.bottom {
            if (x..x + 3).all(|x| is_thumb(x, y)) {
                let top = *top.get_or_insert(y);
                if thumb.is_none_or(|(length, _)| y + 1 - top > length) {
                    thumb = Some((y + 1 - top, y + 1));
                }
            } else {
                top = None;
            }
        }
    }
    let height = region.bottom - region.top;
    thumb
        .filter(|&(length, _)| length >= height / 60)
        .map(|(_, bottom)| region.bottom - bottom > height / 20)
}

impl ItemRow {
    /// A visible card whose chart has not been looked for yet.
    pub(crate) fn new(
        name: String,
        category: String,
        bounds: Rect,
        reading: Reading,
        ink: Ink,
    ) -> Self {
        Self {
            reading,
            ink,
            name,
            category,
            bounds,
            chart_button: None,
            chart_visited: false,
        }
    }

    /// Identifies a visited item independently of its position on the page.
    pub(crate) fn visit_key(&self) -> (String, String) {
        let key = |text: &str| {
            normalize(text)
                .chars()
                .filter(|character| character.is_alphanumeric())
                .collect()
        };
        (key(&self.name), key(&self.category))
    }
}

/// Pixels ignored at the top and bottom of a card when comparing it.
const CARD_EDGE: usize = 3;
/// Largest vertical difference between two detections of the same card.
const CARD_SHIFT: usize = 2;
/// Largest brightness difference for a pixel to count as unchanged.
const CARD_NOISE: u8 = 12;

/// Text column of a card that has already been read.
struct KnownCard {
    /// Recognised item name.
    name: String,
    /// Recognised category beneath the name.
    category: String,
    /// Brightness of the text column, one row of pixels after another.
    pixels: Vec<Vec<u8>>,
}

impl KnownCard {
    /// Compare every pixel, so names one accent apart never match. A card that
    /// changed in any way, for example under the pointer, is read again.
    fn matches(&self, current: &[Vec<u8>]) -> bool {
        let height = self.pixels.len().min(current.len());
        if self.pixels.len().abs_diff(current.len()) > CARD_SHIFT || height <= 4 * CARD_EDGE {
            return false;
        }
        let same = |saved: &[Vec<u8>], fresh: &[Vec<u8>]| {
            saved.iter().zip(fresh).all(|(saved, fresh)| {
                saved.len() == fresh.len()
                    && saved
                        .iter()
                        .zip(fresh)
                        .all(|(a, b)| a.abs_diff(*b) <= CARD_NOISE)
            })
        };
        let inner = CARD_EDGE..height - CARD_EDGE;
        (0..=CARD_SHIFT).any(|shift| {
            let moved = inner.start + shift..inner.end;
            let still = inner.start..inner.end - shift;
            same(&self.pixels[still.clone()], &current[moved.clone()])
                || same(&self.pixels[moved], &current[still])
        })
    }
}

/// Cards from the previous page, recognised by their pixels after a scroll.
#[derive(Default)]
pub(crate) struct KnownCards {
    /// Cards read or recognised on the last page.
    cards: Vec<KnownCard>,
    /// Cards that did not need OCR during this scan.
    pub(crate) reused: usize,
    /// Cards without a readable name, numbered to keep them apart.
    unreadable: usize,
    /// Whether the last page showed a card of the page before it.
    pub(crate) overlaps: bool,
}

/// Detects result cards and reads the text of those not seen on the last page.
pub(crate) async fn recognize(
    image: &Screenshot,
    region: Rect,
    title_height: u32,
    engine: &ocr::Engine,
    known: &mut KnownCards,
) -> Result<Vec<ItemRow>> {
    let rows = card_rows(image, region, title_height);
    if rows.is_empty() {
        return Err(Error::Ocr(
            "no complete item cards found in the HDV results pane".to_string(),
        ));
    }
    let previous = std::mem::take(&mut known.cards);
    let cards: Vec<_> = rows
        .into_iter()
        .map(|row| {
            let pixels = image.brightness(item_text_region(row));
            let seen = previous.iter().find(|card| card.matches(&pixels));
            (row, pixels, seen)
        })
        .collect();
    known.overlaps = previous.is_empty()
        || cards.iter().any(|(_, pixels, seen)| {
            let ink = Ink::new(pixels);
            seen.is_some()
                || previous
                    .iter()
                    .any(|card| Ink::new(&card.pixels).same(&ink))
        });
    let unread: Vec<_> = cards
        .iter()
        .filter(|(_, _, seen)| seen.is_none())
        .map(|&(row, ..)| row)
        .collect();
    let text_region = item_text_region(region);
    let lines = if unread.is_empty() {
        Vec::new()
    } else {
        let crop = image.grayscale_rows(text_region, &unread)?;
        engine.recognize(&crop).await?.lines
    };
    let mut items = Vec::with_capacity(cards.len());
    let mut named = false;
    for (row, pixels, seen) in cards {
        let (text, reading) = if let Some(card) = seen {
            known.reused += 1;
            let text = (card.name.clone(), card.category.clone());
            (Some(text), Reading::Reused)
        } else if let Some(text) = item_from_lines(&lines, text_region, row) {
            (Some(text), Reading::Ocr)
        } else {
            let text_region = item_text_region(row);
            let crop = image.grayscale_crop(text_region)?;
            let result = engine.recognize(&crop).await?;
            let text = item_from_lines(&result.lines, text_region, row);
            (text, Reading::Ocr)
        };
        named |= text.is_some();
        // A card that can't be read is still an item: keep it, or it would be
        // left out of the scan without a trace.
        let (reading, (name, category)) = if let Some(text) = text {
            (reading, text)
        } else {
            known.unreadable += 1;
            let name = format!("Unreadable item {}", known.unreadable);
            (Reading::Unreadable, (name, String::new()))
        };
        let ink = Ink::new(&pixels);
        known.cards.push(KnownCard {
            name: name.clone(),
            category: category.clone(),
            pixels,
        });
        items.push(ItemRow::new(name, category, row, reading, ink));
    }
    if !named {
        return Err(Error::Ocr(
            "no item names matched the visible HDV result cards".to_string(),
        ));
    }
    Ok(items)
}

/// Columns checked on each line of pixels to find the cards.
const CARD_PROBES: u32 = 24;

/// Finds full-height card bands by their background colour. Text can cover many
/// columns of a line, so a quarter of them is enough: between cards, none match.
pub(super) fn card_rows(image: &Screenshot, region: Rect, title_height: u32) -> Vec<Rect> {
    let width = region.right - region.left;
    // From 10% to 90% of the width, which leaves the scrollbar out.
    let probes: [u32; CARD_PROBES as usize] = std::array::from_fn(|index| {
        let index = u32::try_from(index).unwrap_or_default();
        region.left + width / 10 + width * 4 / 5 * index / (CARD_PROBES - 1)
    });
    let is_card = |y| {
        let matching = probes
            .iter()
            .filter(|&&x| {
                let [red, green, blue] = image.pixel(x, y);
                let cool = red >= 38 && blue.saturating_sub(red) >= 22;
                let warm = (55..=135).contains(&red)
                    && red.abs_diff(blue) <= 16
                    && red.min(blue).saturating_sub(green) >= 5;
                cool || warm
            })
            .count();
        matching * 4 >= probes.len()
    };

    let mut rows = Vec::new();
    let mut start = None;
    for y in region.top..region.bottom {
        if is_card(y) {
            start.get_or_insert(y);
        } else if let Some(top) = start.take()
            && top != region.top
            && y - top >= title_height.saturating_mul(2)
        {
            rows.push(Rect {
                top,
                bottom: y,
                ..region
            });
        }
    }
    let mut heights: Vec<_> = rows.iter().map(|row| row.bottom - row.top).collect();
    heights.sort_unstable();
    if let Some(&height) = heights.get(heights.len() / 2) {
        rows.retain(|row| (row.bottom - row.top).abs_diff(height) <= (height / 10).max(2));
    }
    rows
}

/// Limits OCR to the shared name and category column between the icon and level.
fn item_text_region(region: Rect) -> Rect {
    let width = region.right - region.left;
    Rect {
        left: region.left + width * 7 / 50,
        right: region.left + width / 2,
        ..region
    }
}

/// Joins the name lines of a card and separates the final category line.
fn item_from_lines(lines: &[OcrLine], crop: Rect, row: Rect) -> Option<(String, String)> {
    let text_region = item_text_region(row);
    let name_column = text_region.left..text_region.right;
    let mut text_rows = Vec::new();

    for line in lines {
        let mut words = Vec::new();
        let mut top = u32::MAX;
        for word in &line.words {
            let bounds = Rect {
                left: word.left,
                top: word.top,
                right: word.left.saturating_add(word.width),
                bottom: word.top.saturating_add(word.height),
            }
            .to_screen_rect(crop);
            let center_y = u32::midpoint(bounds.top, bounds.bottom);
            if name_column.contains(&bounds.left)
                && (row.top..row.bottom).contains(&center_y)
                && word.text.chars().any(char::is_alphanumeric)
            {
                top = top.min(bounds.top);
                words.push(word.text.as_str());
            }
        }
        if !words.is_empty() {
            text_rows.push((top, words.join(" ")));
        }
    }

    text_rows.sort_by_key(|(top, _)| *top);
    let (_, category) = text_rows.pop()?;
    if text_rows.is_empty() {
        return None;
    }
    let name = text_rows
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    Some((name, category))
}

/// Result of inspecting the item detail panel.
#[derive(Debug)]
pub(crate) enum ChartButton {
    /// An exact chart match or an empty slot at the calibrated Kama offset.
    Anchored(Option<(u32, u32)>),
    /// The price row was confirmed, with or without a chart button.
    Confirmed(Option<(u32, u32)>),
    /// The price row could not be recognized.
    Unconfirmed,
}

/// Left panel region for price label recognition.
fn detail_region(
    image: &Screenshot,
    sidebar: Rect,
    results: Rect,
    title: TitleAnchor,
) -> Result<Rect> {
    let (width, height) = image.dimensions();
    let unit = title.bottom - title.top;
    let detail = Rect {
        left: sidebar.left.saturating_sub(results.right - results.left),
        top: title.top.saturating_sub(2 * unit),
        right: sidebar.left.min(width),
        bottom: title.bottom.saturating_add(9 * unit).min(height),
    };
    if detail.left >= detail.right || detail.top >= detail.bottom {
        return Err(Error::Ocr(
            "no room for the item detail panel beside the HDV".to_string(),
        ));
    }

    Ok(detail)
}

/// Stable part of the detail panel. Only the label is fixed; the amount and icon move.
pub(crate) struct PriceRow {
    /// Bounds of the start of "Prix moyen", excluding the changing amount.
    label: Rect,
    /// Reference luminance of the label from a confirmed detail panel.
    pixels: Vec<u8>,
    /// Previous price strip, used to detect a panel that has not refreshed yet.
    previous: Vec<u8>,
    /// Geometry learned from a scored graph beside a single Kama symbol.
    graph: Option<Graph>,
    /// Fixed height of the average price line in this layout.
    center_y: u32,
}

impl PriceRow {
    /// Measure the fixed label and variable amount on an existing visual frame.
    /// Use the symbol size to separate words without assuming a display scale.
    pub(crate) fn text_widths(
        &self,
        image: &Screenshot,
        panel: &super::hdv::CachedPanel,
    ) -> Option<(u32, u32)> {
        let detail = detail_region(image, panel.region, panel.results, panel.title).ok()?;
        self.measure(image, detail, panel.title.bottom - panel.title.top)
    }

    /// Find the isolated colon between "Prix moyen" and the first price digit.
    fn measure(&self, image: &Screenshot, detail: Rect, unit: u32) -> Option<(u32, u32)> {
        let kama = self.kama(image, detail, unit)?;
        let radius = kama.width.div_ceil(2);
        let top = self.center_y.saturating_sub(radius).max(detail.top);
        let bottom = (self.center_y + radius + 1).min(detail.bottom);
        let end = kama.x.saturating_sub(kama.width / 2);
        let mut words: Vec<(u32, u32)> = Vec::new();
        for x in self.label.left..end {
            if !(top..bottom).any(|y| chart_ink(image.pixel(x, y))) {
                continue;
            }
            if let Some((_, right)) = words.last_mut()
                && x - *right <= (kama.width * 2).div_ceil(5)
            {
                *right = x + 1;
            } else {
                words.push((x, x + 1));
            }
        }
        let last = words.last()?.1;
        let start = words.first()?.0;
        for group in words.windows(3).rev() {
            let &[(middle, _), (colon, right), (amount, _)] = group else {
                continue;
            };
            let label = amount - start;
            if right - colon <= kama.width.div_ceil(4)
                && (6 * kama.width..=10 * kama.width).contains(&label)
                && (3 * kama.width..=5 * kama.width).contains(&(colon - middle))
            {
                return Some((label, last - amount));
            }
        }
        None
    }

    /// Force OCR on the next capture without discarding the calibrated position.
    pub(crate) fn retry(&mut self) {
        self.previous.clear();
    }

    /// Compare the amount and gold symbol independently of the fixed label.
    fn unchanged_price(&mut self, image: &Screenshot, right: u32) -> Result<bool> {
        let strip = image.grayscale_crop(Rect {
            left: self.label.right,
            right,
            ..self.label
        })?;
        let same = self.previous == strip;
        self.previous = strip;
        Ok(same)
    }

    /// Reuse the anchor only while the same label is still visible.
    fn matches(&self, image: &Screenshot) -> Result<bool> {
        let current = image.grayscale_crop(self.label)?;
        let changed = self
            .pixels
            .iter()
            .zip(&current)
            .filter(|(a, b)| a.abs_diff(**b) > 40)
            .count();
        Ok(changed * 12 < current.len())
    }
}

/// Calibrate the label once. Search the narrow price line again for each amount.
pub(crate) async fn chart_button(
    image: &Screenshot,
    panel: &super::hdv::CachedPanel,
    cache: &mut Option<PriceRow>,
    engine: &ocr::Engine,
) -> Result<ChartButton> {
    let detail = detail_region(image, panel.region, panel.results, panel.title)?;
    let unit = panel.title.bottom - panel.title.top;
    find_button(image, detail, unit, cache, engine).await
}

/// Locate a single button in the validated left panel.
async fn find_button(
    image: &Screenshot,
    detail: Rect,
    unit: u32,
    cache: &mut Option<PriceRow>,
    engine: &ocr::Engine,
) -> Result<ChartButton> {
    if let Some(row) = cache.as_mut() {
        if !row.matches(image)? {
            *cache = None;
        } else if !row.previous.is_empty() {
            // Equal prices may still belong to the previous item.
            if row.unchanged_price(image, detail.right)? {
                return Ok(ChartButton::Unconfirmed);
            }
            let kama = row.kama(image, detail, unit);
            if let (Some(graph), Some(symbol)) = (&row.graph, kama)
                && let Some(result) = graph.inspect(image, detail, symbol)
            {
                tracing::debug!(
                    chart_present = matches!(result, ChartButton::Anchored(Some(_))),
                    "Matched calibrated Kama offset"
                );
                return Ok(result);
            }
            if let Some((point, span)) = chart_icon(image, detail, row, unit) {
                return Ok(row.target(image, detail, kama, point, span));
            }
        }
    }

    if cache.is_none()
        && let Some((row, point)) = visual_price_row(image, detail, unit)?
    {
        *cache = Some(row);
        return Ok(ChartButton::Anchored(Some(point)));
    }

    tracing::debug!("Falling back to price label OCR");
    let crop = image.grayscale_crop(detail)?;
    let result = engine.recognize(&crop).await?;
    let Some(price) = price_label(&result.lines, detail) else {
        return Ok(ChartButton::Unconfirmed);
    };
    let label = Rect {
        right: price.right.min(price.left.saturating_add(3 * unit)),
        ..price
    };
    let mut row = PriceRow {
        previous: Vec::new(),
        graph: cache.as_mut().and_then(|saved| saved.graph.take()),
        label,
        pixels: image.grayscale_crop(label)?,
        center_y: u32::midpoint(price.top, price.bottom),
    };
    // The full OCR bounds can include thousands groups. Never target a price digit.
    let Some((point, span)) =
        chart_icon(image, detail, &row, unit).filter(|&((x, _), _)| x > price.right)
    else {
        row.unchanged_price(image, detail.right)?;
        *cache = Some(row);
        return Ok(ChartButton::Confirmed(None));
    };
    let target = row.target(image, detail, row.kama(image, detail, unit), point, span);
    row.unchanged_price(image, detail.right)?;
    *cache = Some(row);
    Ok(target)
}

/// Bootstrap from a unique gold symbol followed by chart axes. Use the
/// rendered text to locate the fixed label, without measuring individual digits.
fn visual_price_row(
    image: &Screenshot,
    detail: Rect,
    unit: u32,
) -> Result<Option<(PriceRow, (u32, u32))>> {
    let mut found = None;
    let mut start = None;
    let mut right = 0;
    // Ignore scenery above the window and in the gap beside the sidebar.
    let gold_end = detail.right.saturating_sub(2 * unit);
    let gold_start = detail.left + (detail.right - detail.left) / 4;
    for y in detail.top..=detail.bottom {
        if y < detail.bottom
            && let Some(x) = (gold_start..gold_end)
                .rev()
                .find(|&x| gold_pixel(image.pixel(x, y)))
        {
            start.get_or_insert(y);
            right = right.max(x);
            continue;
        }
        let Some(top) = start.take() else { continue };
        let edge = std::mem::take(&mut right);
        if !(3..=unit).contains(&(y - top)) || edge < detail.left + 3 * unit {
            continue;
        }
        let center_y = u32::midpoint(top, y);
        if top == detail.top || center_y < detail.top + unit {
            continue;
        }
        let mut left = edge.saturating_sub(unit);
        // Follow the text across thousands separators, stopping at the gap
        // between the price label and the item artwork.
        let mut last = left;
        for x in (detail.left..left).rev() {
            if last - x > unit {
                break;
            }
            if (top..y).any(|py| chart_ink(image.pixel(x, py))) {
                left = x;
                last = x;
            }
        }
        if edge - left < 3 * unit {
            continue;
        }
        let label = Rect {
            left,
            right: left + 2 * unit,
            top,
            bottom: y,
        };
        let mut row = PriceRow {
            label,
            center_y,
            pixels: image.grayscale_crop(label)?,
            previous: Vec::new(),
            graph: None,
        };
        let Some(kama) = row.kama(image, detail, unit) else {
            continue;
        };
        let search = Rect {
            left: kama.x,
            right: detail.right.min(kama.x + 4 * unit),
            ..detail
        };
        let Some((point, span)) = chart_icon(image, search, &row, unit) else {
            continue;
        };
        let Some(graph) = Graph::learn(image, detail, Some(kama), point, span) else {
            continue;
        };
        if found.is_some() {
            return Ok(None);
        }
        row.graph = Some(graph);
        row.unchanged_price(image, detail.right)?;
        found = Some((row, point));
    }
    Ok(found)
}

/// A single compact gold mark on the average price line.
#[derive(Clone, Copy)]
struct Kama {
    /// Horizontal center in screenshot pixels.
    x: u32,
    /// Width used to reject fragments and changes of scale.
    width: u32,
}

impl PriceRow {
    /// Use the scored glyph to validate the calibrated center, never to move it.
    fn target(
        &mut self,
        image: &Screenshot,
        detail: Rect,
        kama: Option<Kama>,
        point: (u32, u32),
        span: u32,
    ) -> ChartButton {
        let Some(graph) = &self.graph else {
            self.graph = Graph::learn(image, detail, kama, point, span);
            return ChartButton::Confirmed(Some(point));
        };
        let Some(center) = kama.and_then(|symbol| graph.center(symbol)) else {
            return ChartButton::Unconfirmed;
        };
        if center.0.abs_diff(point.0) > 2 || center.1.abs_diff(point.1) > 2 {
            tracing::debug!(?center, ?point, "Chart disagrees with calibrated position");
            return ChartButton::Unconfirmed;
        }
        ChartButton::Confirmed(Some(center))
    }

    /// Reject scattered gold or multiple symbols instead of guessing which one to follow.
    fn kama(&self, image: &Screenshot, detail: Rect, unit: u32) -> Option<Kama> {
        let start = self.label.right.max(detail.left);
        // Leave space for the graph to the right of the currency.
        let end = detail.right.saturating_sub(2 * unit);
        let mut left = end;
        let mut right = start;
        let mut count = 0;
        let top = self.center_y.saturating_sub(unit / 2).max(detail.top);
        let bottom = self.center_y.saturating_add(unit / 2).min(detail.bottom);
        for y in top..bottom {
            for x in start..end {
                if gold_pixel(image.pixel(x, y)) {
                    left = left.min(x);
                    right = right.max(x);
                    count += 1;
                }
            }
        }
        let width = right.checked_sub(left)? + 1;
        (width >= 3 && width <= unit && count >= width * width / 5).then_some(Kama {
            x: u32::midpoint(left, right),
            width,
        })
    }
}

/// A verified chart shape and its position relative to the moving currency symbol.
struct Graph {
    /// Width of the currency mark.
    kama_width: u32,
    /// Horizontal distance from the currency center to the graph center.
    offset: u32,
    /// Vertical center on the fixed price line.
    y: u32,
    /// Half width of the sampled square.
    radius: u32,
    /// Bright axes and inner strokes from the calibration frame.
    mask: Vec<bool>,
}

impl Graph {
    /// Only learn from a symbol at the expected distance from a scored chart.
    fn learn(
        image: &Screenshot,
        detail: Rect,
        kama: Option<Kama>,
        (x, y): (u32, u32),
        span: u32,
    ) -> Option<Self> {
        let kama = kama?;
        let offset = x.checked_sub(kama.x)?;
        if !(span..=5 * span / 2).contains(&offset) {
            return None;
        }
        let radius = span / 2;
        let mask = graph_mask(image, detail, x, y, radius)?;
        Some(Self {
            kama_width: kama.width,
            offset,
            y,
            radius,
            mask,
        })
    }

    /// Only the horizontal position of the Kama symbol varies with the price.
    fn center(&self, kama: Kama) -> Option<(u32, u32)> {
        if kama.width.abs_diff(self.kama_width) > 1 {
            return None;
        }
        let x = kama.x.checked_add(self.offset)?;
        tracing::debug!(
            kama_x = kama.x,
            offset = self.offset,
            x,
            y = self.y,
            "Calibrated chart position"
        );
        Some((x, self.y))
    }

    /// A partial or shifted glyph needs scoring on the same frame.
    fn inspect(&self, image: &Screenshot, detail: Rect, kama: Kama) -> Option<ChartButton> {
        let (x, _) = self.center(kama)?;
        let mask = graph_mask(image, detail, x, self.y, self.radius)?;
        if mask == self.mask {
            Some(ChartButton::Anchored(Some((x, self.y))))
        } else if !mask.contains(&true) {
            Some(ChartButton::Anchored(None))
        } else {
            None
        }
    }
}

/// Sample the expected chart slot only when it fits inside the detail panel.
fn graph_mask(image: &Screenshot, detail: Rect, x: u32, y: u32, radius: u32) -> Option<Vec<bool>> {
    let left = x.checked_sub(radius)?;
    let top = y.checked_sub(radius)?;
    if left < detail.left
        || top < detail.top
        || x + radius >= detail.right
        || y + radius >= detail.bottom
    {
        return None;
    }
    Some(
        (top..=y + radius)
            .flat_map(|py| (left..=x + radius).map(move |px| chart_ink(image.pixel(px, py))))
            .collect(),
    )
}

/// Require both a white graph and the gold kama glyph immediately to its left.
/// Scan past the variable-width digits. Multiple separated matches are unsafe.
fn chart_icon(
    image: &Screenshot,
    detail: Rect,
    row: &PriceRow,
    unit: u32,
) -> Option<((u32, u32), u32)> {
    let bright = |x, y| chart_ink(image.pixel(x, y));
    let mut button: Option<(u32, u32)> = None;
    let mut best_score = 0;
    let mut best_span = 0;
    let left = row.label.right.max(detail.left);
    let right = detail.right;
    for span in ((unit * 3 / 5).clamp(7, 20)..=(unit * 9 / 10).clamp(9, 24)).rev() {
        let top = row.center_y.max(detail.top + span);
        let bottom = row.center_y.saturating_add(unit).min(detail.bottom);
        for y in top..bottom {
            for x in left..right.saturating_sub(span) {
                let Some(score) = chart_score(x, y, span, bright) else {
                    continue;
                };
                let point = (x + span / 2, y - span / 2);
                if point.1.abs_diff(row.center_y) > unit / 3
                    || !kama_before_graph(point, span, |px, py| image.pixel(px, py))
                {
                    continue;
                }
                if let Some((px, py)) = button
                    && (px.abs_diff(point.0) > span || py.abs_diff(point.1) > span)
                {
                    return None;
                }
                if score > best_score {
                    best_score = score;
                    best_span = span;
                    button = Some(point);
                }
            }
        }
    }
    button.map(|point| (point, best_span))
}

/// Gold pixels shared by calibration and the quick currency lookup.
fn gold_pixel([red, green, blue]: [u8; 3]) -> bool {
    red >= 160 && green >= 110 && red.saturating_sub(blue) >= 80 && green.saturating_sub(blue) >= 45
}

/// In the HDV theme the kama symbol is about two graph widths before the center.
fn kama_before_graph((x, y): (u32, u32), span: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> bool {
    let Some(left) = x.checked_sub(5 * span / 2) else {
        return false;
    };
    let mut gold = 0;
    for py in y - span / 2..y + span / 2 {
        for px in left..x - span {
            if gold_pixel(pixel(px, py)) {
                gold += 1;
            }
        }
    }
    gold >= span * span / 6
}

/// Locates the `Prix moyen` label independently of the price amount.
fn price_label(lines: &[OcrLine], crop: Rect) -> Option<Rect> {
    for line in lines {
        for (index, left) in line.words.iter().enumerate() {
            let label = normalize(&left.text);
            let label = label.trim_end_matches(|character: char| !character.is_alphanumeric());
            let label_end = match label {
                "prixmoyen" => index,
                label if label.starts_with("prixmoyen:") => index,
                "prix" => {
                    let Some(_) = line.words.get(index + 1).filter(|word| {
                        let text = normalize(&word.text);
                        text == "moyen" || text.starts_with("moyen:")
                    }) else {
                        continue;
                    };
                    index + 1
                }
                _ => continue,
            };
            let right = line.words[label_end + 1..]
                .iter()
                .skip_while(|word| !word.text.chars().any(char::is_alphanumeric))
                .take_while(|word| {
                    word.text
                        .trim_start()
                        .starts_with(|character: char| character.is_ascii_digit())
                })
                .last()
                .unwrap_or(&line.words[label_end]);
            return Some(
                Rect {
                    left: left.left,
                    top: left.top.min(right.top),
                    right: right.left.saturating_add(right.width),
                    bottom: left
                        .top
                        .saturating_add(left.height)
                        .max(right.top.saturating_add(right.height)),
                }
                .to_screen_rect(crop),
            );
        }
    }
    None
}

/// Neutral bright pixels shared by detection and template matching.
fn chart_ink(pixel @ [red, green, blue]: [u8; 3]) -> bool {
    luminance(pixel) >= 140 && red.max(green).max(blue) - red.min(green).min(blue) <= 45
}

/// Reward longer axes, subtracting one point for each missing pixel so that
/// extending a complete glyph into empty space cannot move its center.
fn chart_score(x: u32, y: u32, span: u32, bright: impl Fn(u32, u32) -> bool) -> Option<usize> {
    let support = (span * 3 / 4) as usize;
    let vertical = (0..span).filter(|&offset| bright(x, y - offset)).count();
    if vertical < support {
        return None;
    }
    let horizontal = (0..span).filter(|&offset| bright(x + offset, y)).count();
    if horizontal < support || !(3..span).any(|dx| (3..span).any(|dy| bright(x + dx, y - dy))) {
        return None;
    }
    Some(2 * (vertical + horizontal - span as usize))
}

/// Title pixels and close position from a confirmed market chart.
pub(crate) struct CachedChart {
    /// Screen bounds of the chart title.
    title: Rect,
    /// Reference mask of the title.
    title_pixels: Vec<u8>,
    /// Output size at detection.
    dimensions: (u32, u32),
    /// Center of the close button.
    close: (u32, u32),
    /// Optional regional capture for faster checks.
    header: Option<ChartHeader>,
}

/// Reference image captured through the same logical region as later samples.
struct ChartHeader {
    /// Logical region passed to grim.
    geometry: String,
    /// Reference mask of the header strip.
    pixels: Vec<u8>,
}

impl CachedChart {
    /// Records a regional reference after full-output chart detection succeeds.
    pub(crate) async fn remember_header(
        &mut self,
        program: &str,
        output: &capture::OutputInfo,
    ) -> Result<()> {
        self.header = None;
        let (width, height) = self.dimensions;
        let (x, y) = self.close;
        let pad = (self.title.bottom - self.title.top).max(4);
        let region = Rect {
            left: self.title.left.min(x).saturating_sub(pad),
            top: self.title.top.min(y).saturating_sub(pad),
            right: self.title.right.max(x).saturating_add(pad).min(width),
            bottom: self.title.bottom.max(y).saturating_add(pad).min(height),
        };
        let Some(geometry) = output.region_geometry(region, self.dimensions) else {
            return Ok(());
        };
        let pixels = capture_header(program, &geometry).await?;
        if pixels.contains(&0) {
            self.header = Some(ChartHeader { geometry, pixels });
        }
        Ok(())
    }

    /// Checks the header strip and returns the saved X when it matches.
    pub(crate) async fn regional_close(&self, program: &str) -> Result<Option<(u32, u32)>> {
        let Some(header) = &self.header else {
            return Ok(None);
        };
        let current = capture_header(program, &header.geometry).await?;
        if current.len() != header.pixels.len() {
            return Ok(None);
        }
        let (ink, changed, _) = compare_masks(&header.pixels, &current);
        Ok((changed <= ink / 4).then_some(self.close))
    }

    /// Checks whether the chart disappeared from its confirmed location.
    pub(crate) async fn header_disappeared(&self, program: &str) -> Result<bool> {
        let Some(header) = &self.header else {
            return Ok(false);
        };
        let current = capture_header(program, &header.geometry).await?;
        if current.len() != header.pixels.len() {
            return Ok(false);
        }
        let (ink, _, missing) = compare_masks(&header.pixels, &current);
        Ok(missing > ink / 2)
    }

    /// Checks the saved title and close glyph on a fresh capture.
    pub(crate) fn matches(&self, image: &Screenshot) -> Result<bool> {
        if self.dimensions != image.dimensions() {
            return Ok(false);
        }
        let current = image.masked_title_crop(self.title)?;
        let (ink, changed, _) = compare_masks(&self.title_pixels, &current);
        let arm = ((self.title.bottom - self.title.top) / 3).clamp(3, 8);
        let (x, y) = self.close;
        Ok(ink > 0
            && changed <= ink / 4
            && cross_score(x, y, arm, |x, y| luminance(image.pixel(x, y)) >= 130) >= 3 * arm)
    }
}

/// Captures and masks just the chart header strip.
async fn capture_header(program: &str, geometry: &str) -> Result<Vec<u8>> {
    let png = capture::capture_region(program, geometry).await?;
    let image = Screenshot::decode(&png)?;
    let (right, bottom) = image.dimensions();
    image.masked_title_crop(Rect {
        left: 0,
        top: 0,
        right,
        bottom,
    })
}

/// A missing chart title is recoverable. A visible chart without a safe close target is not.
pub(crate) async fn chart_close(
    image: &Screenshot,
    engine: &ocr::Engine,
    cache: &mut Option<CachedChart>,
) -> Result<Option<(u32, u32)>> {
    if let Some(saved) = cache.as_ref()
        && saved.matches(image)?
    {
        return Ok(Some(saved.close));
    }

    let mask = image.title_mask()?;
    let result = engine.recognize(&mask).await?;
    let Some(title) = chart_title(&result.lines) else {
        return Ok(None);
    };
    let unit = title.bottom - title.top;
    let (_, right, _) = title_seam(image, title, unit)
        .ok_or_else(|| Error::Ocr("could not locate the market chart header".to_string()))?;
    let (width, height) = image.dimensions();
    let arm = (unit / 3).clamp(3, 8);
    let center_y = u32::midpoint(title.top, title.bottom);
    let expected_x = right.saturating_sub(unit);
    let left = right.saturating_sub(2 * unit).max(title.right).max(arm);
    let end = right
        .saturating_sub(unit / 3)
        .min(width.saturating_sub(arm));
    let top = center_y.saturating_sub(unit / 3).max(arm);
    let bottom = center_y
        .saturating_add(unit / 3)
        .min(height.saturating_sub(arm));
    let bright = |x, y| luminance(image.pixel(x, y)) >= 130;

    let mut best = None;
    for y in top..bottom {
        for x in left..end {
            let score = cross_score(x, y, arm, bright);
            if score >= 3 * arm {
                let distance = x.abs_diff(expected_x) + y.abs_diff(center_y);
                let candidate = (score, std::cmp::Reverse(distance), x, y);
                if best.is_none_or(|previous| candidate > previous) {
                    best = Some(candidate);
                }
            }
        }
    }
    let close = best
        .map(|(_, _, x, y)| (x, y))
        .ok_or_else(|| Error::Ocr("could not locate the market chart close button".to_string()))?;
    *cache = Some(CachedChart {
        title,
        title_pixels: image.masked_title_crop(title)?,
        dimensions: image.dimensions(),
        close,
        header: None,
    });
    Ok(Some(close))
}

/// Locates the chart title from the OCR result for the masked screenshot.
fn chart_title(lines: &[OcrLine]) -> Option<Rect> {
    let mut matches = lines
        .iter()
        .flat_map(|line| line.words.windows(3))
        .filter_map(|words| {
            if [
                normalize(&words[0].text),
                normalize(&words[1].text),
                normalize(&words[2].text),
            ] != ["cours", "du", "marche"]
            {
                return None;
            }
            let top = words.iter().map(|word| word.top).min()?;
            let bottom = words
                .iter()
                .map(|word| word.top.saturating_add(word.height))
                .max()?;
            (bottom - top >= 4).then_some(Rect {
                left: words[0].left,
                top,
                right: words[2].left.saturating_add(words[2].width),
                bottom,
            })
        });
    let title = matches.next()?;
    matches.next().is_none().then_some(title)
}

/// Counts bright pixels along the two diagonals of a close glyph.
fn cross_score(x: u32, y: u32, arm: u32, bright: impl Fn(u32, u32) -> bool) -> u32 {
    (0..=2 * arm)
        .map(|offset| {
            let column = x - arm + offset;
            u32::from(bright(column, y - arm + offset))
                + u32::from(bright(column, y + arm - offset))
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::types::OcrWord;

    fn engine(program: &str) -> ocr::Engine {
        ocr::Engine::new(program, "fra")
    }

    fn row(name: &str) -> ItemRow {
        ItemRow {
            name: name.to_string(),
            category: "Fruit".to_string(),
            bounds: Rect {
                left: 0,
                top: 0,
                right: 1,
                bottom: 1,
            },
            chart_button: None,
            chart_visited: false,
            reading: Reading::Ocr,
            ink: Ink::new(&[]),
        }
    }

    #[test]
    fn matches_visited_items_across_ocr_spacing_and_accents() {
        assert_eq!(row("Riz Cola").visit_key(), row("RizCola").visit_key());
        assert_eq!(row("Blé d’Or").visit_key(), row("ble d'or").visit_key());
        assert_ne!(row("Blé").visit_key(), row("Citron").visit_key());
    }

    /// Cards 40 pixels high on a dark list. Each letter is a distinct bar pattern.
    fn list(letters: &str, top: u32) -> (Screenshot, Vec<Rect>) {
        let card = |index: u32| Rect {
            left: 0,
            right: 200,
            top: top + index * 44,
            bottom: top + index * 44 + 40,
        };
        let codes: Vec<u32> = letters.chars().map(u32::from).collect();
        let cards = (0..).zip(&codes).map(|(index, _)| card(index)).collect();
        let image = Screenshot::fixture(200, 260, |x, y| {
            let Some(row) = y.checked_sub(top).filter(|row| row % 44 < 40) else {
                return [20, 22, 30];
            };
            let Some(code) = codes.get((row / 44) as usize) else {
                return [20, 22, 30];
            };
            let bit = x.saturating_sub(30) / 6;
            if (30..78).contains(&x) && (10..20).contains(&(row % 44)) && code >> bit & 1 == 1 {
                [235; 3]
            } else {
                [42, 48, 70]
            }
        });
        (image, cards)
    }

    /// Remember a page as if its cards had just been read.
    fn remember(letters: &str, top: u32) -> KnownCards {
        let (image, cards) = list(letters, top);
        KnownCards {
            cards: letters
                .chars()
                .zip(cards)
                .map(|(letter, row)| KnownCard {
                    name: letter.to_string(),
                    category: "Fruit".to_string(),
                    pixels: image.brightness(item_text_region(row)),
                })
                .collect(),
            ..KnownCards::default()
        }
    }

    #[tokio::test]
    async fn cards_seen_before_a_scroll_are_not_read_again() -> Result<()> {
        let mut known = remember("ABCDE", 6);
        let (image, _) = list("BCDE", 13);
        let region = Rect {
            left: 0,
            top: 0,
            right: 200,
            bottom: 260,
        };
        // Any OCR call would fail.
        let items = recognize(&image, region, 14, &engine("false"), &mut known).await?;
        let names: Vec<_> = items.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, ["B", "C", "D", "E"]);
        assert_eq!(items[0].bounds.top, 13);
        assert_eq!(known.reused, 4);
        assert!(known.overlaps);
        assert!(items.iter().all(|item| item.reading == Reading::Reused));

        // A page with nothing in common and no readable name.
        let (image, _) = list("XYZ", 6);
        assert!(
            recognize(&image, region, 14, &engine("true"), &mut known)
                .await
                .is_err()
        );
        assert!(!known.overlaps);
        let mut known = remember("ABCDE", 6);

        // An unreadable card is kept beside the readable ones.
        let (image, _) = list("DEF", 6);
        let items = recognize(&image, region, 14, &engine("true"), &mut known).await?;
        assert_eq!(items[2].reading, Reading::Unreadable);
        assert_eq!(items[2].name, "Unreadable item 1");

        // F is new, so the page needs a read.
        let (image, _) = list("CDEG", 6);
        assert!(
            recognize(&image, region, 14, &engine("false"), &mut known)
                .await
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn a_scrollbar_above_the_end_means_more_items() {
        let region = Rect {
            left: 0,
            top: 0,
            right: 533,
            bottom: 657,
        };
        let list = |thumb: std::ops::Range<u32>| {
            Screenshot::fixture(533, 657, |x, y| match x {
                523..528 if thumb.contains(&y) => [153, 133, 151],
                521..530 => [51, 47, 46],
                _ => [74, 64, 74],
            })
        };
        assert_eq!(more_below(&list(116..134), region), Some(true));
        assert_eq!(more_below(&list(632..650), region), Some(false));
        assert_eq!(more_below(&list(0..0), region), None);
    }

    /// Sizes and colours measured on a 1080p game screen, where the middle line
    /// of a card holds both the name and the level.
    #[test]
    fn text_on_one_line_does_not_split_its_card() {
        let (width, height) = (533, 657);
        for (left, right) in [(0, width), (0, width - 13), (8, width), (15, width - 5)] {
            let region = Rect {
                left,
                top: 0,
                right,
                bottom: height,
            };
            let cards: Vec<_> = (0..8)
                .map(|index| Rect {
                    top: 50 + index * 151 / 2,
                    bottom: 50 + index * 151 / 2 + 70,
                    ..region
                })
                .collect();
            let image = Screenshot::fixture(width, height, |x, y| {
                let card = cards
                    .iter()
                    .find(|card| (card.top..card.bottom).contains(&y));
                match card {
                    Some(card) if (22..510).contains(&x) => match (x, y - card.top) {
                        // Name lines, then the level centred beside the second.
                        (79..243, 8..22 | 28..42) | (300..328, 29..41) => [235; 3],
                        (79..110, 51..63) => [160, 155, 160],
                        (453..495, 29..41) => [255; 3],
                        _ => [74, 64, 74],
                    },
                    _ => [42, 38, 36],
                }
            });
            assert_eq!(card_rows(&image, region, 17), cards, "{left}..{right}");
            // A page starting inside the first card must leave it out.
            let cut = Rect { top: 60, ..region };
            assert_eq!(card_rows(&image, cut, 17), cards[1..]);
        }
    }

    #[test]
    fn a_highlight_does_not_change_the_text() {
        let (image, cards) = list("AB", 6);
        let plain = image.brightness(item_text_region(cards[0]));
        let lit: Vec<Vec<u8>> = plain
            .iter()
            .map(|row| row.iter().map(|value| value.saturating_add(20)).collect())
            .collect();
        let other = image.brightness(item_text_region(cards[1]));
        assert!(Ink::new(&plain).same(&Ink::new(&lit)));
        assert!(Ink::new(&plain).same(&Ink::new(&lit[2..])));
        assert!(!Ink::new(&plain).same(&Ink::new(&other)));
    }

    #[test]
    fn a_small_difference_makes_a_card_unknown() {
        let known = remember("A", 6);
        let (image, cards) = list("A", 6);
        let mut pixels = image.brightness(item_text_region(cards[0]));
        assert!(known.cards[0].matches(&pixels));
        assert!(known.cards[0].matches(&pixels[1..]));
        // One accent of three pixels.
        pixels[8][40..43].fill(200);
        assert!(!known.cards[0].matches(&pixels));
    }

    /// Synthetic fixed label with movable currency and chart marks on a dark row.
    fn price_line(graphs: &[u32], currency: bool, label: bool) -> Screenshot {
        Screenshot::fixture(360, 60, |x, y| {
            if label && (10..48).contains(&x) && (14..26).contains(&y) && x % 2 == 0 {
                return [210; 3];
            }
            for &center in graphs {
                if currency && (center - 30..center - 21).contains(&x) && (15..25).contains(&y) {
                    return [240, 190, 15];
                }
                let axis = x == center - 7 && (13..=27).contains(&y)
                    || y == 27 && (center - 7..=center + 7).contains(&x);
                if axis || (x.abs_diff(center) <= 3 && y == 19) {
                    return [220; 3];
                }
            }
            [32; 3]
        })
    }

    #[tokio::test]
    async fn cached_row_follows_price_width_without_ocr() -> Result<()> {
        let detail = Rect {
            left: 0,
            top: 0,
            right: 360,
            bottom: 60,
        };
        let label = Rect {
            left: 10,
            top: 14,
            right: 48,
            bottom: 26,
        };
        let mut cache = Some(PriceRow {
            previous: vec![0],
            graph: None,
            label,
            pixels: price_line(&[140], true, true).grayscale_crop(label)?,
            center_y: 20,
        });
        for expected in [140_u32, 190, 125] {
            let frame = price_line(&[expected], true, true);
            let result =
                find_button(&frame, detail, 18, &mut cache, &engine("no-ocr-allowed")).await?;
            if expected == 140 {
                assert!(matches!(result, ChartButton::Confirmed(Some((140, 20)))));
            } else {
                assert!(matches!(result, ChartButton::Anchored(Some((x, 20))) if x == expected));
            }
        }
        let stale = price_line(&[125], true, true);
        let result = find_button(&stale, detail, 18, &mut cache, &engine("no-ocr-allowed")).await?;
        assert!(matches!(result, ChartButton::Unconfirmed));
        let empty =
            Screenshot::fixture(
                360,
                60,
                |x, y| {
                    if x >= 110 { [32; 3] } else { stale.pixel(x, y) }
                },
            );
        let result = find_button(&empty, detail, 18, &mut cache, &engine("no-ocr-allowed")).await?;
        assert!(matches!(result, ChartButton::Anchored(None)));
        let shifted = Screenshot::fixture(360, 60, |x, y| {
            if x >= 110 {
                stale.pixel(x - 2, y)
            } else {
                stale.pixel(x, y)
            }
        });
        let result =
            find_button(&shifted, detail, 18, &mut cache, &engine("no-ocr-allowed")).await?;
        assert!(matches!(result, ChartButton::Confirmed(Some((125, 20)))));
        let vertical = Screenshot::fixture(360, 60, |x, y| {
            if x >= 110 {
                stale.pixel(x, y.saturating_sub(2))
            } else {
                stale.pixel(x, y)
            }
        });
        let result =
            find_button(&vertical, detail, 18, &mut cache, &engine("no-ocr-allowed")).await?;
        assert!(matches!(result, ChartButton::Confirmed(Some((125, 20)))));
        let far = Screenshot::fixture(360, 60, |x, y| {
            if x >= 110 {
                stale.pixel(x - 5, y)
            } else {
                stale.pixel(x, y)
            }
        });
        let result = find_button(&far, detail, 18, &mut cache, &engine("no-ocr-allowed")).await?;
        assert!(matches!(result, ChartButton::Unconfirmed));
        let result = find_button(&stale, detail, 18, &mut cache, &engine("no-ocr-allowed")).await?;
        assert!(matches!(result, ChartButton::Anchored(Some((125, 20)))));
        let Some(row) = cache else {
            return Err(Error::Ocr("lost price anchor".into()));
        };
        assert!(!row.matches(&price_line(&[140], true, false))?);
        for frame in [
            price_line(&[], true, true),
            price_line(&[140], false, true),
            price_line(&[140, 210], true, true),
        ] {
            assert!(row.kama(&frame, detail, 18).is_none());
            assert!(chart_icon(&frame, detail, &row, 18).is_none());
        }
        Ok(())
    }

    #[tokio::test]
    async fn missing_chart_title_is_recoverable_but_ocr_tool_failure_is_not() {
        let frame = Screenshot::fixture(8, 8, |_, _| [0; 3]);
        let mut cache = None;
        // A successful process with empty output models an unreadable title.
        assert!(matches!(
            chart_close(&frame, &engine("true"), &mut cache).await,
            Ok(None)
        ));
        assert!(
            chart_close(&frame, &engine("false"), &mut cache)
                .await
                .is_err()
        );
    }

    /// Draw groups with variable separator widths. The last digit determines
    /// the actual position of the Kama and chart, independently of digit count.
    fn grouped_price(text: &str, gap: u32) -> (Screenshot, u32) {
        let mut x = 138;
        let mut digits = Vec::new();
        for ch in text.chars() {
            if ch == ' ' {
                x += gap;
            } else {
                digits.push(x);
                x += 16;
            }
        }
        let center = x + 34;
        let frame = Screenshot::fixture(420, 60, |px, y| {
            let label = (10..130).contains(&px) && px % 3 == 0;
            let number = digits.iter().any(|&left| (left..left + 11).contains(&px));
            if (label || number) && (14..26).contains(&y) {
                return [210; 3];
            }
            if (center - 30..center - 21).contains(&px) && (15..25).contains(&y) {
                return [240, 190, 15];
            }
            if px == center - 7 && (13..=27).contains(&y)
                || y == 27 && (center - 7..=center + 7).contains(&px)
                || px.abs_diff(center) <= 3 && y == 19
            {
                return [220; 3];
            }
            [32; 3]
        });
        (frame, center)
    }

    #[test]
    fn measures_price_words_and_ignores_gold_in_the_gutter() -> Result<()> {
        let detail = Rect {
            left: 0,
            top: 0,
            right: 240,
            bottom: 60,
        };
        let image = Screenshot::fixture(240, 60, |x, y| {
            if (16..25).contains(&y) {
                if (127..136).contains(&x) || x >= 227 {
                    return [240, 190, 15];
                }
                // A split first word, second word, colon and amount.
                if (40..50).contains(&x)
                    || (55..59).contains(&x)
                    || (64..99).contains(&x)
                    || x == 104
                    || (110..121).contains(&x)
                {
                    return [220; 3];
                }
            }
            [32; 3]
        });
        let label = Rect {
            left: 40,
            top: 16,
            right: 68,
            bottom: 25,
        };
        let row = PriceRow {
            label,
            pixels: image.grayscale_crop(label)?,
            previous: Vec::new(),
            graph: None,
            center_y: 20,
        };
        assert_eq!(row.measure(&image, detail, 14), Some((70, 11)));
        Ok(())
    }

    #[tokio::test]
    async fn follows_thousands_separators_from_the_first_frame_without_ocr() -> Result<()> {
        let detail = Rect {
            left: 0,
            top: 0,
            right: 420,
            bottom: 60,
        };
        let mut cache = None;
        for (price, gap) in [
            ("300 000 000", 8),
            ("618", 0),
            ("987 151", 6),
            ("300 000 000", 12),
        ] {
            let (image, expected) = grouped_price(price, gap);
            let result =
                find_button(&image, detail, 18, &mut cache, &engine("no-ocr-allowed")).await?;
            assert!(matches!(result, ChartButton::Anchored(Some((x, 20))) if x == expected));
        }
        Ok(())
    }

    #[tokio::test]
    async fn failed_click_forces_ocr_even_with_a_visible_graph() -> Result<()> {
        let detail = Rect {
            left: 0,
            top: 0,
            right: 420,
            bottom: 60,
        };
        let (image, _) = grouped_price("300 000 000", 8);
        let mut cache = None;
        find_button(&image, detail, 18, &mut cache, &engine("no-ocr-allowed")).await?;
        if let Some(row) = cache.as_mut() {
            row.retry();
        }
        assert!(
            find_button(&image, detail, 18, &mut cache, &engine("false"))
                .await
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn distinguishes_a_chart_glyph_from_bare_axes() {
        let axes = |x: u32, y: u32| x == 10 || y == 20;
        assert_eq!(chart_score(10, 20, 10, axes), None);
        assert!(chart_score(10, 20, 10, |x, y| { axes(x, y) || (x == 16 && y == 14) }).is_some());
    }

    /// Creates a line from the upscaled OCR result.
    fn line(text: &str, x: u32, y: u32) -> OcrLine {
        OcrLine {
            page: 1,
            block: 1,
            paragraph: 1,
            line: y,
            text: text.to_string(),
            words: vec![OcrWord {
                page: 1,
                block: 1,
                paragraph: 1,
                line: y,
                text: text.to_string(),
                left: x,
                top: y,
                width: 60,
                height: 20,
                confidence: 90.0,
            }],
        }
    }

    #[test]
    fn close_glyph_requires_both_diagonals() {
        let arm = 4;
        let one = cross_score(10, 10, arm, |x, y| x == y);
        let both = cross_score(10, 10, arm, |x, y| x == y || x + y == 20);
        assert!(one < 3 * arm);
        assert!(both >= 3 * arm);
    }

    #[test]
    fn recognizes_a_fused_price_label() {
        let crop = Rect {
            left: 100,
            top: 200,
            right: 350,
            bottom: 400,
        };
        let lines = [line("Prixmoyen:", 20, 40)];
        assert_eq!(
            price_label(&lines, crop),
            Some(Rect {
                left: 110,
                top: 220,
                right: 140,
                bottom: 230
            })
        );
    }

    #[test]
    fn recognizes_a_price_label_with_an_attached_amount() {
        let crop = Rect {
            left: 100,
            top: 200,
            right: 350,
            bottom: 400,
        };
        let fused = line("Prixmoyen:2164", 20, 40);
        let mut split = line("Prix", 20, 40);
        split.words.extend(line("moyen:2164", 80, 40).words);

        assert_eq!(
            price_label(&[fused], crop).map(|price| price.right),
            Some(140)
        );
        assert_eq!(
            price_label(&[split], crop).map(|price| price.right),
            Some(170)
        );
    }

    #[test]
    fn price_anchor_extends_past_all_parts_of_the_amount() {
        let crop = Rect {
            left: 100,
            top: 200,
            right: 350,
            bottom: 400,
        };
        let mut price = line("Prixmoyen:", 20, 40);
        for (text, x) in [(":", 85), ("31", 100), ("107", 170), ("#", 240)] {
            price.words.extend(line(text, x, 40).words);
        }
        assert_eq!(
            price_label(&[price], crop),
            Some(Rect {
                left: 110,
                top: 220,
                right: 215,
                bottom: 230
            })
        );
    }

    #[test]
    fn keeps_wrapped_item_names_and_excludes_other_columns() -> Result<()> {
        let crop = Rect {
            left: 200,
            top: 100,
            right: 700,
            bottom: 600,
        };
        let row = Rect {
            left: 200,
            top: 150,
            right: 700,
            bottom: 225,
        };
        let lines = [
            line("I", 120, 120),
            line("Aile de Larve", 140, 120),
            line("de Koutoulou", 140, 148),
            line("Aile", 140, 186),
            line("200", 560, 120),
            line("92 083", 820, 120),
            line("Alliage Ivre", 140, 300),
        ];

        let (name, category) = item_from_lines(&lines, crop, row)
            .ok_or_else(|| Error::Ocr("expected a result card".to_string()))?;
        assert_eq!(name, "Aile de Larve de Koutoulou");
        assert_eq!(category, "Aile");
        Ok(())
    }
}
