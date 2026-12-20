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
}

/// Only probe another named item on a separate row below the first.
pub(crate) fn next_probe_row(first: &ItemRow, page: &[ItemRow]) -> Option<usize> {
    let name = first.visit_key().0;
    page.iter().position(|row| {
        let candidate = row.visit_key().0;
        row.bounds.top >= first.bounds.bottom && !candidate.is_empty() && candidate != name
    })
}

/// Prefer the original second item, then another known name at its current position.
/// A category OCR change alone should never prevent the second click.
pub(crate) fn resolve_probe_row(
    first: &ItemRow,
    original: &[ItemRow],
    current: &[ItemRow],
) -> Option<usize> {
    let first_name = first.visit_key().0;
    original.iter().find_map(|prior| {
        let name = prior.visit_key().0;
        if name.is_empty() || name == first_name || prior.bounds.top < first.bounds.bottom {
            return None;
        }
        current
            .iter()
            .position(|row| row.bounds.top >= first.bounds.bottom && row.visit_key().0 == name)
    })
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

impl ItemRow {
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

/// Detects result cards and reads the text column in each card.
pub(crate) async fn recognize(
    image: &Screenshot,
    region: Rect,
    title_height: u32,
    program: &str,
    language: &str,
) -> Result<Vec<ItemRow>> {
    let rows = card_rows(image, region, title_height);
    if rows.is_empty() {
        return Err(Error::Ocr(
            "no complete item cards found in the HDV results pane".to_string(),
        ));
    }
    let text_region = item_text_region(region);
    let crop = image.grayscale_crop(text_region)?;
    let result = ocr::recognize(program, language, &crop).await?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        if let Some(item) = item_from_lines(&result.lines, text_region, row) {
            items.push(item);
            continue;
        }

        let text_region = item_text_region(row);
        tracing::debug!(?row, "Retrying item OCR on the card text column");
        let crop = image.grayscale_crop(text_region)?;
        let result = ocr::recognize(program, language, &crop).await?;
        if let Some(item) = item_from_lines(&result.lines, text_region, row) {
            items.push(item);
        } else {
            tracing::debug!(?row, "Item name or category unreadable after retry");
        }
    }
    if items.is_empty() {
        return Err(Error::Ocr(
            "no item names matched the visible HDV result cards".to_string(),
        ));
    }
    Ok(items)
}

/// Finds full-height card bands by sampling their background between text columns.
pub(super) fn card_rows(image: &Screenshot, region: Rect, title_height: u32) -> Vec<Rect> {
    let width = region.right - region.left;
    let probes = [4, 5, 6].map(|column| region.left + column * width / 10);
    let is_card = |y| {
        probes
            .iter()
            .filter(|&&x| {
                let [red, green, blue] = image.pixel(x, y);
                let cool = red >= 38 && blue.saturating_sub(red) >= 22;
                let warm = (55..=135).contains(&red)
                    && red.abs_diff(blue) <= 16
                    && red.min(blue).saturating_sub(green) >= 5;
                cool || warm
            })
            .count()
            >= 2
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

/// Builds an item from the name lines and the final category line.
fn item_from_lines(lines: &[OcrLine], crop: Rect, row: Rect) -> Option<ItemRow> {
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
    Some(ItemRow {
        name,
        category,
        bounds: row,
        chart_button: None,
        chart_visited: false,
    })
}

/// Result of inspecting the item detail panel.
pub(crate) enum ChartButton {
    /// The price row was confirmed, with or without a chart button.
    Confirmed(Option<(u32, u32)>),
    /// The price row could not be recognized.
    Unconfirmed {
        /// Exact grayscale image passed to Tesseract.
        crop: Vec<u8>,
        /// Text returned by Tesseract.
        text: String,
    },
}

/// Shared region for OCR and the independent visual probe.
pub(crate) fn detail_region(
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

/// Finds the chart icon to the right of the price label in the item detail panel.
pub(crate) async fn chart_button(
    image: &Screenshot,
    sidebar: Rect,
    results: Rect,
    title: TitleAnchor,
    program: &str,
    language: &str,
) -> Result<ChartButton> {
    let detail = detail_region(image, sidebar, results, title)?;
    let unit = title.bottom - title.top;
    let crop = image.grayscale_crop(detail)?;
    let result = ocr::recognize(program, language, &crop).await?;
    let Some(price) = price_label(&result.lines, detail) else {
        let text = result
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(ChartButton::Unconfirmed { crop, text });
    };
    let center_y = u32::midpoint(price.top, price.bottom);
    let span = (unit * 3 / 4).clamp(7, 20);
    let left = price.right.saturating_add(unit / 2);
    let right = price.right.saturating_add(12 * unit).min(detail.right);
    let top = center_y.saturating_sub(unit / 2).max(detail.top);
    let bottom = center_y.saturating_add(unit).min(detail.bottom);
    let bright = |x, y| {
        let pixel @ [red, green, blue] = image.pixel(x, y);
        luminance(pixel) >= 140 && red.max(green).max(blue) - red.min(green).min(blue) <= 45
    };

    let mut button: Option<(u32, u32)> = None;
    for y in top.max(detail.top + span)..bottom {
        for x in left..right.saturating_sub(span) {
            if !has_chart_axes(x, y, span, bright) {
                continue;
            }

            let point = (x + span / 2, y - span / 2);
            if let Some((previous_x, previous_y)) = button {
                if previous_x.abs_diff(point.0) > span || previous_y.abs_diff(point.1) > span {
                    return Err(Error::Ocr(
                        "found multiple chart icon candidates".to_string(),
                    ));
                }
            } else {
                button = Some(point);
            }
        }
    }
    Ok(ChartButton::Confirmed(button))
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

/// Matches bright left and bottom axes with a visible mark inside the graph.
fn has_chart_axes(x: u32, y: u32, span: u32, bright: impl Fn(u32, u32) -> bool) -> bool {
    let support = (span * 3 / 4) as usize;
    (0..span).filter(|&offset| bright(x, y - offset)).count() >= support
        && (0..span).filter(|&offset| bright(x + offset, y)).count() >= support
        && (3..span).any(|dx| (3..span).any(|dy| bright(x + dx, y - dy)))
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

/// Confirms the chart window and returns the center of its close glyph.
pub(crate) async fn chart_close(
    image: &Screenshot,
    program: &str,
    language: &str,
    cache: &mut Option<CachedChart>,
) -> Result<(u32, u32)> {
    if let Some(saved) = cache.as_ref()
        && saved.matches(image)?
    {
        tracing::debug!("Reusing the confirmed market chart close position");
        return Ok(saved.close);
    }

    let mask = image.title_mask()?;
    let result = ocr::recognize(program, language, &mask).await?;
    let title = chart_title(&result.lines)
        .ok_or_else(|| Error::Ocr("could not confirm the Cours du marché window".to_string()))?;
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
    Ok(close)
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
        }
    }

    #[test]
    fn probe_skips_overlapping_and_duplicate_rows() {
        let first = row("Kouartz");
        let mut duplicate = row("Kou artz");
        duplicate.bounds.top = 2;
        duplicate.bounds.bottom = 3;
        let mut second = row("Kobalite");
        assert_eq!(next_probe_row(&first, &[]), None);
        assert_eq!(next_probe_row(&first, std::slice::from_ref(&second)), None);
        second.bounds.top = 4;
        second.bounds.bottom = 5;
        assert_eq!(
            next_probe_row(&first, &[duplicate, second, row("Ferrite")]),
            Some(1)
        );
    }

    fn below(name: &str, top: u32) -> ItemRow {
        let mut item = row(name);
        item.bounds.top = top;
        item.bounds.bottom = top + 1;
        item
    }

    #[test]
    fn probe_tolerates_category_noise_and_uses_fresh_positions() {
        let first = row("Kobalite");
        let original = [below("Kouartz", 2), below("Ferrite", 4)];
        let mut moved = below("Kouartz", 6);
        moved.category = "Fru1t".into();
        assert_eq!(
            resolve_probe_row(&first, &original, &[below("Ferrite", 4), moved]),
            Some(1)
        );
    }

    #[test]
    fn probe_uses_another_known_item_when_second_is_unreadable() {
        let first = row("Kobalite");
        let original = [below("Kouartz", 2), below("Ferrite", 4)];
        let current = [
            row("Kouartz"),
            below("Kobalite", 2),
            below("Unknown", 4),
            below("Ferrite", 6),
        ];
        assert_eq!(resolve_probe_row(&first, &original, &current), Some(3));
        assert_eq!(resolve_probe_row(&first, &original, &current[..3]), None);
    }

    #[test]
    fn matches_visited_items_across_ocr_spacing_and_accents() {
        assert_eq!(row("Riz Cola").visit_key(), row("RizCola").visit_key());
        assert_eq!(row("Blé d’Or").visit_key(), row("ble d'or").visit_key());
        assert_ne!(row("Blé").visit_key(), row("Citron").visit_key());
    }

    #[test]
    fn distinguishes_a_chart_glyph_from_bare_axes() {
        let axes = |x: u32, y: u32| x == 10 || y == 20;
        assert!(!has_chart_axes(10, 20, 10, axes));
        assert!(has_chart_axes(10, 20, 10, |x, y| {
            axes(x, y) || (x == 16 && y == 14)
        }));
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

        let item = item_from_lines(&lines, crop, row)
            .ok_or_else(|| Error::Ocr("expected a result card".to_string()))?;
        assert_eq!(item.name, "Aile de Larve de Koutoulou");
        assert_eq!(item.category, "Aile");
        assert_eq!(item.bounds, row);
        Ok(())
    }
}
