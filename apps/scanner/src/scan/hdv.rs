//! Locates the market title and panel in a screenshot.

use std::io::{Cursor, Write};

use serde::Serialize;

use crate::{
    prelude::*,
    scan::types::{OcrLine, OcrWord},
};

/// Count reference ink, changed pixels and erased ink in one pass over two masks.
pub(crate) fn compare_masks(reference: &[u8], current: &[u8]) -> (usize, usize, usize) {
    let (mut ink, mut changed, mut erased) = (0, 0, 0);
    for (&before, &after) in reference.iter().zip(current) {
        ink += usize::from(before == 0);
        changed += usize::from(before != after);
        erased += usize::from(before == 0 && after != 0);
    }
    (ink, changed, erased)
}

/// Normalized market title with spaces removed.
const TITLE: &str = "hoteldevente";

/// Integer scale of the preprocessed images sent to Tesseract.
pub(crate) const OCR_SCALE: u32 = 2;

/// A rectangle in screenshot pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct Rect {
    /// Left edge in screenshot pixels.
    pub left: u32,
    /// Top edge in screenshot pixels.
    pub top: u32,
    /// Right edge in screenshot pixels, exclusive.
    pub right: u32,
    /// Bottom edge in screenshot pixels, exclusive.
    pub bottom: u32,
}

/// Raw screenshot coordinates of the market title.
pub(crate) type TitleAnchor = Rect;

impl Rect {
    /// Maps bounds from an upscaled OCR crop into screenshot pixels.
    pub(crate) fn to_screen_rect(self, crop: Self) -> Self {
        Self {
            left: crop.left.saturating_add(self.left / OCR_SCALE),
            top: crop.top.saturating_add(self.top / OCR_SCALE),
            right: crop
                .right
                .min(crop.left.saturating_add(self.right.div_ceil(OCR_SCALE))),
            bottom: crop
                .bottom
                .min(crop.top.saturating_add(self.bottom.div_ceil(OCR_SCALE))),
        }
    }

    /// Returns the union of the first word and every subsequent word.
    fn from_words(first: &OcrWord, rest: &[&OcrWord]) -> Self {
        let mut bounds = Self {
            left: first.left,
            top: first.top,
            right: first.left.saturating_add(first.width),
            bottom: first.top.saturating_add(first.height),
        };
        for word in rest {
            bounds.left = bounds.left.min(word.left);
            bounds.top = bounds.top.min(word.top);
            bounds.right = bounds.right.max(word.left.saturating_add(word.width));
            bounds.bottom = bounds.bottom.max(word.top.saturating_add(word.height));
        }
        if rest.len() >= 2 {
            let words = || std::iter::once(first).chain(rest.iter().copied());
            let mut heights: Vec<_> = words().map(|word| word.height).collect();
            heights.sort_unstable();
            let height = heights[heights.len() / 2];
            if bounds.bottom - bounds.top > height.saturating_add(height / 2) {
                let mut centers: Vec<_> = words()
                    .map(|word| word.top.saturating_add(word.height / 2))
                    .collect();
                centers.sort_unstable();
                let top = centers[centers.len() / 2].saturating_sub(height / 2);
                bounds.top = bounds.top.max(top);
                bounds.bottom = bounds.bottom.min(top.saturating_add(height));
            }
        }
        bounds
    }
}

/// Folds French accents and case, then collapses runs of whitespace.
pub(crate) fn normalize(text: &str) -> String {
    let folded: String = text
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|character| !('\u{0300}'..='\u{036f}').contains(character))
        .map(|character| match character {
            'à' | 'â' | 'ä' => 'a',
            'ç' => 'c',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ÿ' => 'y',
            other => other,
        })
        .collect();
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Locates the unique best title match using OCR lines and word positions.
pub(crate) fn find_title(words: &[OcrWord], lines: &[OcrLine]) -> Result<TitleAnchor> {
    let mut exact = Vec::new();
    let mut approximate = Vec::new();
    for line in lines {
        record_line_matches(line, &mut exact, &mut approximate);
    }

    let mut ordered: Vec<_> = words
        .iter()
        .filter(|word| {
            word.width > 0 && word.height > 0 && word.text.chars().any(char::is_alphanumeric)
        })
        .collect();
    ordered.sort_by_key(|word| (word.page, word.left, word.top));

    for (index, first) in ordered.iter().copied().enumerate() {
        let mut text = title_letters(&first.text);
        let mut following = Vec::new();
        let mut right = first.left.saturating_add(first.width);
        for next in ordered[index + 1..].iter().copied() {
            if next.page != first.page || next.left > right.saturating_add(first.height) {
                break;
            }
            if next.left < right || !same_visual_row(first, next) {
                continue;
            }

            let letters = title_letters(&next.text);
            if letters.is_empty() {
                continue;
            }
            text.push_str(&letters);
            following.push(next);
            right = next.left.saturating_add(next.width);
            record_match(first, &following, &text, &mut exact, &mut approximate);
            if text.chars().count() > TITLE.len() {
                break;
            }
        }
        record_match(
            first,
            &[],
            &title_letters(&first.text),
            &mut exact,
            &mut approximate,
        );
    }

    let best = if exact.is_empty() { approximate } else { exact };
    match best.as_slice() {
        [anchor] => Ok(*anchor),
        [] => Err(Error::Ocr(
            "could not locate the Hôtel de vente title".to_string(),
        )),
        _ => Err(Error::Ocr(
            "found multiple Hôtel de vente title matches".to_string(),
        )),
    }
}

/// Matches title words in Tesseract line order, allowing overlapping boxes.
fn record_line_matches(
    line: &OcrLine,
    exact: &mut Vec<TitleAnchor>,
    approximate: &mut Vec<TitleAnchor>,
) {
    let words: Vec<_> = line
        .words
        .iter()
        .filter(|word| word.width > 0 && word.height > 0)
        .map(|word| (word, title_letters(&word.text)))
        .filter(|(_, letters)| !letters.is_empty())
        .collect();

    for (index, (first, letters)) in words.iter().enumerate() {
        let mut text = letters.clone();
        let mut following = Vec::new();
        for (next, letters) in &words[index + 1..] {
            text.push_str(letters);
            if text.chars().count() > TITLE.len() + 1 {
                break;
            }
            following.push(*next);
            record_match(first, &following, &text, exact, approximate);
        }
    }
}

/// Extracts title letters and digits independently of OCR word boundaries.
fn title_letters(text: &str) -> String {
    normalize(text)
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect()
}

/// Checks that the two word boxes overlap vertically by at least half the shorter word.
fn same_visual_row(first: &OcrWord, next: &OcrWord) -> bool {
    let bottom = first
        .top
        .saturating_add(first.height)
        .min(next.top.saturating_add(next.height));
    let top = first.top.max(next.top);
    bottom.saturating_sub(top) >= first.height.min(next.height).div_ceil(2)
}

/// Records distinct occurrences and keeps exact matches separate from fuzzy matches.
fn record_match(
    first: &OcrWord,
    rest: &[&OcrWord],
    text: &str,
    exact: &mut Vec<TitleAnchor>,
    approximate: &mut Vec<TitleAnchor>,
) {
    let target: Vec<_> = TITLE.chars().collect();
    let candidate: Vec<_> = text.chars().collect();
    let matches = if text == TITLE {
        exact
    } else if within_one_edit(&candidate, &target) {
        approximate
    } else {
        return;
    };
    let anchor = TitleAnchor::from_words(first, rest);
    if !matches.contains(&anchor) {
        matches.push(anchor);
    }
}

/// Accepts a single substitution, insertion, or deletion.
fn within_one_edit(left: &[char], right: &[char]) -> bool {
    let (short, long) = if left.len() <= right.len() {
        (left, right)
    } else {
        (right, left)
    };
    if long.len() - short.len() > 1 {
        return false;
    }
    let prefix = short.iter().zip(long).take_while(|(a, b)| a == b).count();
    if prefix == short.len() {
        return true;
    }
    if short.len() == long.len() {
        short[prefix + 1..] == long[prefix + 1..]
    } else {
        short[prefix..] == long[prefix + 1..]
    }
}

/// The market window and its scrollable filter sidebar.
#[derive(Debug, Serialize)]
pub(crate) struct HdvPanel {
    /// Outer panel bounds in screenshot pixels.
    pub bounds: Rect,
    /// Category label and checkbox crop in screenshot pixels.
    pub category_region: Rect,
    /// Sidebar scrollbar geometry when its track and thumb are visible.
    pub scrollbar: Option<Scrollbar>,
}

/// The visible sidebar scrollbar track and thumb in screenshot pixels.
#[derive(Debug, Serialize)]
pub(crate) struct Scrollbar {
    /// Bounds of the full track, including the portion above the category crop.
    pub track: Rect,
    /// Bounds of the visible thumb.
    pub thumb: Rect,
    /// Whether the thumb touches the top of the track.
    pub at_top: bool,
    /// Whether the thumb touches the bottom of the track.
    pub at_bottom: bool,
}

/// Fixed HDV geometry for one scan of a stationary window.
#[derive(Debug)]
pub(crate) struct CachedPanel {
    /// Confirmed title bounds used to focus the panel.
    pub title: TitleAnchor,
    /// Full sidebar viewport, including the area above the first category.
    pub region: Rect,
    /// Item results pane, excluding the category sidebar.
    pub results: Rect,
    /// Scrollbar track, which stays fixed while its thumb moves.
    track: Option<Rect>,
    /// Crop used to confirm that the title is still in place.
    title_region: Rect,
    /// Bright-text mask from the first confirmed capture.
    title_pixels: Vec<u8>,
    /// Dimensions of the output at the start of the scan.
    dimensions: (u32, u32),
}

impl CachedPanel {
    /// Locates the panel and saves the fixed geometry.
    pub(crate) fn new(image: &Screenshot, title: TitleAnchor, items: bool) -> Result<Self> {
        let (panel, persistent_split) = match locate_panel(image, title) {
            Ok(panel) => (panel, false),
            Err(error) if items => {
                let panel =
                    panel_bounds_with_sidebar(image, title, persistent_sidebar_region, false)
                        .ok_or(error)?;
                tracing::info!("Using persistent HDV divider for item scan");
                (panel, true)
            }
            Err(error) => return Err(error),
        };
        let track = panel.scrollbar.map(|bar| bar.track);
        let (left, top) = if let Some(rail) = track {
            (rail.right.max(panel.category_region.right), rail.top)
        } else if persistent_split {
            // A confirmed split already includes the gutter in the results pane.
            (panel.category_region.right, panel.category_region.top)
        } else if items {
            // The first category label may be below the first item. Start above the cards.
            let unit = title.bottom - title.top;
            let top = title.bottom.saturating_add(2 * unit);
            // Leave room for the narrow gutter between the sidebar and item cards.
            tracing::info!("Using panel edges for item scan without a category scrollbar");
            (
                panel.category_region.right.saturating_add(unit.div_ceil(2)),
                top,
            )
        } else {
            return Err(Error::Ocr(
                "could not locate the HDV scrollbar at startup".into(),
            ));
        };
        let title_region = image
            .title_region(title)
            .ok_or_else(|| Error::Ocr("could not crop the confirmed HDV title".to_string()))?;
        let results = Rect {
            left,
            top,
            right: panel.bounds.right,
            bottom: panel.category_region.bottom,
        };
        if results.left >= results.right || results.top >= results.bottom {
            return Err(Error::Ocr("invalid HDV results pane bounds".to_string()));
        }
        Ok(Self {
            title,
            region: Rect {
                top,
                ..panel.category_region
            },
            results,
            track,
            title_region,
            title_pixels: image.masked_title_crop(title_region)?,
            dimensions: image.dimensions(),
        })
    }

    /// Confirms the saved title position and reads the current thumb.
    pub(crate) fn observe(&self, image: &Screenshot) -> Result<Option<Scrollbar>> {
        if image.dimensions() != self.dimensions {
            return Err(Error::Ocr(
                "output dimensions changed during the HDV scan".to_string(),
            ));
        }

        let current = image.masked_title_crop(self.title_region)?;
        let (text_pixels, changed, _) = compare_masks(&self.title_pixels, &current);
        if text_pixels == 0 || changed > text_pixels / 4 {
            return Err(Error::Ocr(
                "HDV title changed at its saved position".to_string(),
            ));
        }

        let Some(track) = self.track else {
            return Ok(None);
        };
        let unit = self.title.bottom - self.title.top;
        let reference = self
            .region
            .right
            .checked_sub(unit)
            .ok_or_else(|| Error::Ocr("invalid saved HDV sidebar bounds".to_string()))?;
        Ok(read_scrollbar_thumb(image, track, reference, unit))
    }
}

/// Screenshot pixels in row-major order.
#[derive(Debug)]
pub(crate) struct Screenshot {
    /// Width in pixels.
    width: u32,
    /// Height in pixels.
    height: u32,
    /// Decoded pixel values.
    pixels: Vec<[u8; 3]>,
}

impl Screenshot {
    /// Build a small synthetic image for pixel-based detector tests.
    #[cfg(test)]
    pub(crate) fn fixture(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> Self {
        let mut pixels = Vec::new();
        for y in 0..height {
            for x in 0..width {
                pixels.push(pixel(x, y));
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Decodes a PNG capture, expanding palette and low-bit-depth images.
    pub(crate) fn decode(png: &[u8]) -> Result<Self> {
        let mut decoder = png::Decoder::new(Cursor::new(png));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let image_error =
            |error| Error::Input(format!("could not decode live PNG capture: {error}"));
        let mut reader = decoder.read_info().map_err(image_error)?;
        let size = reader
            .output_buffer_size()
            .filter(|&size| size <= 128 * 1024 * 1024)
            .ok_or_else(|| Error::Input("PNG exceeds the screenshot size limit".to_string()))?;
        let mut bytes = vec![0; size];
        let frame = reader.next_frame(&mut bytes).map_err(image_error)?;
        let pixels = &bytes[..frame.buffer_size()];
        let pixels = match frame.color_type {
            png::ColorType::Rgb => pixels.as_chunks::<3>().0.to_vec(),
            png::ColorType::Rgba => pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&[red, green, blue, _]| [red, green, blue])
                .collect(),
            png::ColorType::Grayscale => pixels.iter().map(|&p| [p; 3]).collect(),
            png::ColorType::GrayscaleAlpha => pixels
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[gray, _]| [gray; 3])
                .collect(),
            png::ColorType::Indexed => {
                return Err(Error::Input("PNG palette was not expanded".to_string()));
            }
        };
        Ok(Self {
            width: frame.width,
            height: frame.height,
            pixels,
        })
    }

    /// Dimensions of the full output capture in physical pixels.
    pub(crate) fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Crops the last known title with room for small movements and OCR box variation.
    pub(crate) fn title_region(&self, title: TitleAnchor) -> Option<Rect> {
        let height = title.bottom.checked_sub(title.top)?;
        let region = Rect {
            left: title.left.saturating_sub(height / 2),
            top: title.top.saturating_sub(height / 3),
            right: title.right.saturating_add(height / 2).min(self.width),
            bottom: title.bottom.saturating_add(height / 2).min(self.height),
        };
        (region.left < region.right && region.top < region.bottom).then_some(region)
    }

    /// Encodes bright, nearly neutral text for full-frame title recognition.
    pub(crate) fn title_mask(&self) -> Result<Vec<u8>> {
        let mut pgm = Vec::new();
        writeln!(pgm, "P5\n{} {}\n255", self.width, self.height)?;
        pgm.extend(self.pixels.iter().map(|&[red, green, blue]| {
            let darkest = red.min(green).min(blue);
            let brightest = red.max(green).max(blue);
            if darkest >= 200 && brightest - darkest <= 32 {
                0
            } else {
                255
            }
        }));
        Ok(pgm)
    }

    /// Encodes the title crop with dark text on a white background.
    pub(crate) fn masked_title_crop(&self, region: Rect) -> Result<Vec<u8>> {
        self.encode_ocr_crop(region, |_, [red, green, blue]| {
            let darkest = red.min(green).min(blue);
            let brightest = red.max(green).max(blue);
            if darkest >= 185 && brightest - darkest <= 45 {
                0
            } else {
                255
            }
        })
    }

    /// Encodes an upscaled, contrast-stretched grayscale crop as PGM.
    pub(crate) fn grayscale_crop(&self, region: Rect) -> Result<Vec<u8>> {
        self.encode_ocr_crop(region, |_, pixel| ocr_gray(pixel))
    }

    /// Like `grayscale_crop`, but black outside the given rows. Word positions
    /// still map to the whole region.
    pub(crate) fn grayscale_rows(&self, region: Rect, rows: &[Rect]) -> Result<Vec<u8>> {
        self.encode_ocr_crop(region, |y, pixel| {
            if rows.iter().any(|row| (row.top..row.bottom).contains(&y)) {
                ocr_gray(pixel)
            } else {
                0
            }
        })
    }

    /// Brightness of a region, one row of pixels after another.
    pub(crate) fn brightness(&self, region: Rect) -> Vec<Vec<u8>> {
        (region.top..region.bottom)
            .map(|y| {
                (region.left..region.right)
                    .map(|x| luminance(self.pixel(x, y)))
                    .collect()
            })
            .collect()
    }

    /// Encodes a cropped image at the scale used by the OCR coordinate mapping.
    /// The transform also gets the row in the screenshot.
    fn encode_ocr_crop(
        &self,
        region: Rect,
        transform: impl Fn(u32, [u8; 3]) -> u8,
    ) -> Result<Vec<u8>> {
        let width = region.right - region.left;
        let height = region.bottom - region.top;
        let mut pgm = Vec::new();
        writeln!(
            pgm,
            "P5
{} {}
255",
            width * OCR_SCALE,
            height * OCR_SCALE
        )?;
        for y in 0..height * OCR_SCALE {
            for x in 0..width * OCR_SCALE {
                pgm.push(transform(
                    region.top + y / OCR_SCALE,
                    self.pixel(region.left + x / OCR_SCALE, region.top + y / OCR_SCALE),
                ));
            }
        }
        Ok(pgm)
    }

    /// Reads a pixel inside the screenshot.
    pub(crate) fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        self.pixels[y as usize * self.width as usize + x as usize]
    }
}

/// Stretches the contrast of light text on the dark HDV panels.
fn ocr_gray(pixel: [u8; 3]) -> u8 {
    luminance(pixel).saturating_sub(35).saturating_mul(2)
}

/// Converts RGB to an integer grayscale value.
pub(crate) fn luminance([red, green, blue]: [u8; 3]) -> u8 {
    u16::midpoint(
        u16::from(green),
        u16::midpoint(u16::from(red), u16::from(blue)),
    )
    .to_le_bytes()[0]
}

/// Finds the panel using an already decoded screenshot.
pub(crate) fn locate_panel(image: &Screenshot, title: TitleAnchor) -> Result<HdvPanel> {
    panel_bounds(image, title)
        .ok_or_else(|| Error::Ocr("could not locate the HDV panel boundaries".to_string()))
}

/// A clipped category can hide the pixels above the footer divider. Confirm
/// the divider against the fill below it and the transition across the results.
/// All sample positions are relative to this run's title and sidebar.
fn shared_footer(
    image: &Screenshot,
    left: u32,
    split: u32,
    right: u32,
    y: u32,
    unit: u32,
    fill: [u8; 3],
) -> bool {
    let below = y + (unit / 4).max(2);
    let inside = y + unit / 2;
    if inside >= image.height {
        return false;
    }
    let footer_fill = |x| {
        [below, inside]
            .into_iter()
            .all(|row| color_distance(image.pixel(x, row), fill) <= 24)
    };
    let sidebar_step = (split - left) / 8;
    let mut background = 0;
    let mut contrast = 0;
    for column in 1..8 {
        let x = left + column * sidebar_step;
        if footer_fill(x) {
            background += 1;
            if image.pixel(x, y)[0].saturating_sub(image.pixel(x, below)[0]) >= 10 {
                contrast += 1;
            }
        }
    }
    if background < 5 || contrast < 4 {
        return false;
    }
    let result_step = (right - split) / 10;
    (1..10)
        .filter(|&column| {
            let x = split + column * result_step;
            footer_fill(x)
                && (0..=3)
                    .any(|dy| color_distance(image.pixel(x, y - dy), image.pixel(x, below)) >= 25)
        })
        .count()
        >= 7
}

/// Locate the visible sidebar between its background and footer divider.
fn sidebar_region(image: &Screenshot, left: u32, right: u32, seam: u32, unit: u32) -> Option<Rect> {
    let inset = (right - left) / 12;
    let sample_y = seam.checked_add((9 * unit).max((right - left) / 3))?;
    let sample_end = sample_y.checked_add(unit)?;
    if sample_end > image.height {
        return None;
    }
    let sample_x = left + inset;
    let mut samples: Vec<_> = (sample_y - unit..sample_end)
        .map(|y| image.pixel(sample_x, y))
        .collect();
    samples.sort_unstable();
    let fill = samples[samples.len() / 2];
    // Slight shading across the sidebar can shift all three channels.
    let matches_fill = |x, y| color_distance(image.pixel(x, y), fill) <= 15;
    let viewport_right = boundary(
        (sample_x..left + 5 * inset).find(|&x| {
            (sample_y - unit..sample_end)
                .filter(|&y| matches_fill(x, y))
                .count()
                < unit as usize
        }),
        "sidebar right edge",
    )?;
    if viewport_right < left + 2 * inset || !panel_color(fill) {
        tracing::warn!(
            viewport_right,
            left,
            ?fill,
            "Sidebar width or background rejected"
        );
        return None;
    }

    let sidebar_step = (viewport_right - left) / 8;
    let fills_row = |y| {
        (1..8)
            .filter(|&column| matches_fill(left + column * sidebar_step, y))
            .count()
            >= 5
    };
    let (viewport_top, fill_end) = boundary(
        longest_run(seam..sample_end, unit, fills_row),
        "sidebar background span",
    )?;
    if viewport_top > sample_y || fill_end <= sample_y {
        tracing::warn!(
            viewport_top,
            fill_end,
            sample_y,
            "Sidebar background span missed sample row"
        );
        return None;
    }
    // The last partially visible label can obscure pixels just above the divider.
    let viewport_bottom = boundary(
        (sample_y + 3 * unit..image.height).find(|&y| {
            let divider_probes = (1..8)
                .filter(|&column| {
                    let x = left + column * sidebar_step;
                    let before = image.pixel(x, y - 1);
                    let divider = image.pixel(x, y);
                    divider[0].saturating_sub(before[0]) >= 10
                        && (1..=3).any(|dy| matches_fill(x, y - dy))
                })
                .count();
            divider_probes >= 5
                && (1..=3).any(|offset| y + offset < image.height && fills_row(y + offset))
                || shared_footer(image, left, viewport_right, right, y, unit, fill)
        }),
        "sidebar footer",
    )?;
    Some(Rect {
        left,
        top: viewport_top,
        right: viewport_right,
        bottom: viewport_bottom,
    })
}

/// Find a tall split even when an icon grid or accordion interrupts the sidebar fill.
fn persistent_sidebar_region(
    image: &Screenshot,
    left: u32,
    right: u32,
    seam: u32,
    unit: u32,
) -> Option<Rect> {
    let width = right - left;
    let sample_top = seam.checked_add(width / 6)?;
    let sample_end = seam.checked_add(2 * width / 3)?.min(image.height);
    if sample_end <= sample_top + 2 * unit {
        return None;
    }

    let rows: Vec<_> = (sample_top..sample_end)
        .step_by((unit / 3).max(1) as usize)
        .collect();
    // Estimate the dominant sidebar background over many rows and columns,
    // instead of sampling one narrow strip through the category icons.
    let mut samples: Vec<_> = rows
        .iter()
        .flat_map(|&y| {
            (left + width / 12..left + width / 4)
                .step_by((unit / 2).max(1) as usize)
                .map(move |x| image.pixel(x, y))
        })
        .collect();
    samples.sort_unstable();
    let fill = *samples.get(samples.len() / 2)?;
    if !panel_color(fill) {
        return None;
    }

    let counts: Vec<_> = (left..right)
        .map(|x| {
            rows.iter()
                .filter(|&&y| color_distance(image.pixel(x, y), fill) <= 15)
                .count()
        })
        .collect();
    let band = (unit / 2).max(2) as usize;
    let total = rows.len() * band;
    // A real divider separates sustained sidebar fill from sustained results
    // background. Reject isolated buttons and text edges on either side.
    let split = (width / 6..width / 2)
        .filter_map(|offset| {
            let x = offset as usize;
            let before: usize = counts.get(x.checked_sub(band)?..x)?.iter().sum();
            let after: usize = counts.get(x..x + band)?.iter().sum();
            (before * 4 >= total * 3 && after * 4 <= total)
                .then_some((before.saturating_sub(after), left + offset))
        })
        .max()
        .map(|(_, x)| x)?;
    // Accordion separators only cross the sidebar. Require the footer to
    // change the results pane as well, before accepting any click geometry.
    let bottom = (sample_end..image.height)
        .find(|&y| shared_footer(image, left, split, right, y, unit, fill))?;
    tracing::info!(
        split,
        bottom,
        "Confirmed persistent item results boundaries"
    );
    Some(Rect {
        left,
        top: seam.saturating_add(unit),
        right: split,
        bottom,
    })
}

/// Uses the title seam to bound the market and the sidebar fill to locate its viewport.
fn panel_bounds(image: &Screenshot, title: TitleAnchor) -> Option<HdvPanel> {
    panel_bounds_with_sidebar(image, title, sidebar_region, true)
}

/// Locate the panel using the selected sidebar detector.
fn panel_bounds_with_sidebar(
    image: &Screenshot,
    title: TitleAnchor,
    sidebar: impl FnOnce(&Screenshot, u32, u32, u32, u32) -> Option<Rect>,
    category_scrollbar: bool,
) -> Option<HdvPanel> {
    let unit = title.bottom.checked_sub(title.top)?;
    if unit < 4
        || title.left >= title.right
        || title.right > image.width
        || title.bottom >= image.height
    {
        return None;
    }

    let (left, right, seam) = boundary(title_seam(image, title, unit), "title-bar seam")?;
    let inset = (right - left) / 12;
    let probes = [
        left + inset,
        left + 3 * inset,
        left + 8 * inset,
        right - inset,
    ];
    let top = boundary(
        strongest_row_edge(
            image,
            &probes,
            title.top.saturating_sub(2 * unit).max(1),
            title.top,
        ),
        "panel top edge",
    )?;

    let category_region = sidebar(image, left, right, seam, unit)?;
    let viewport_bottom = category_region.bottom;
    let bottom = boundary(
        strongest_row_edge(
            image,
            &probes,
            viewport_bottom + unit,
            viewport_bottom
                .saturating_add(5 * unit)
                .min(image.height - 1),
        ),
        "panel bottom edge",
    )?;

    Some(HdvPanel {
        bounds: Rect {
            left,
            top,
            right,
            bottom,
        },
        category_region,
        scrollbar: if category_scrollbar {
            find_scrollbar(image, category_region, seam, unit)
        } else {
            None
        },
    })
}

/// Logs the specific boundary that could not be located.
fn boundary<T>(result: Option<T>, name: &str) -> Option<T> {
    if result.is_none() {
        tracing::warn!(boundary = name, "HDV boundary not found");
    }
    result
}

/// Finds a tall, bright strip next to the category crop and locates its thumb.
fn find_scrollbar(image: &Screenshot, region: Rect, seam: u32, unit: u32) -> Option<Scrollbar> {
    let edge = region.right;
    let reference = edge.checked_sub(unit)?;
    let search_left = edge.saturating_sub(unit / 3).max(region.left);
    let search_right = edge.saturating_add(unit).min(image.width);
    let track_at = |x| {
        longest_run(seam..region.bottom, (unit / 2).max(1), |y| {
            let rail = image.pixel(x, y);
            let sidebar = image.pixel(reference, y);
            rail[0] >= sidebar[0].saturating_add(7) && panel_color(rail)
        })
    };
    let minimum_track_height = (region.bottom - seam) * 2 / 3;
    let (column, (top, bottom)) = (search_left..search_right)
        .filter_map(|x| track_at(x).map(|track| (x, track)))
        .max_by_key(|&(_, (start, end))| end - start)?;
    if bottom - top < minimum_track_height {
        return None;
    }

    let tolerance = (unit / 4).max(1);
    let same_track = |x| {
        track_at(x).is_some_and(|(start, end)| {
            start.abs_diff(top) <= tolerance && end.abs_diff(bottom) <= tolerance
        })
    };
    let left = (search_left..column)
        .rev()
        .take_while(|&x| same_track(x))
        .last()
        .unwrap_or(column);
    let right = (column + 1..search_right)
        .take_while(|&x| same_track(x))
        .last()
        .unwrap_or(column)
        + 1;
    let track = Rect {
        left,
        top,
        right,
        bottom,
    };
    read_scrollbar_thumb(image, track, reference, unit)
}

/// Reads the thumb inside a previously located scrollbar track.
fn read_scrollbar_thumb(
    image: &Screenshot,
    track: Rect,
    reference: u32,
    unit: u32,
) -> Option<Scrollbar> {
    let Rect {
        left,
        right,
        top,
        bottom,
    } = track;
    let tolerance = (unit / 4).max(1);
    let center = u32::midpoint(left, right - 1);
    let mut sidebar_samples: Vec<_> = (top..bottom)
        .map(|y| image.pixel(reference, y)[0])
        .collect();
    sidebar_samples.sort_unstable();
    let thumb_threshold = sidebar_samples[sidebar_samples.len() / 2].saturating_add(35);
    let (thumb_top, thumb_bottom) = longest_run(top..bottom, 0, |y| {
        image.pixel(center, y)[0] >= thumb_threshold
    })?;
    if thumb_bottom - thumb_top < unit / 2 {
        return None;
    }

    Some(Scrollbar {
        track,
        thumb: Rect {
            left,
            top: thumb_top,
            right,
            bottom: thumb_bottom,
        },
        at_top: thumb_top.abs_diff(top) <= tolerance,
        at_bottom: thumb_bottom.abs_diff(bottom) <= tolerance,
    })
}

/// Returns the longest run, allowing bounded gaps between matching rows.
fn longest_run(
    rows: std::ops::Range<u32>,
    max_gap: u32,
    matches: impl Fn(u32) -> bool,
) -> Option<(u32, u32)> {
    let mut best = None;
    let mut start = None;
    let mut gap = 0;
    for y in rows {
        if matches(y) {
            gap = 0;
            let first = *start.get_or_insert(y);
            if best.is_none_or(|(left, right)| y + 1 - first > right - left) {
                best = Some((first, y + 1));
            }
        } else {
            gap += 1;
            if gap > max_gap {
                start = None;
            }
        }
    }
    best
}

/// Accept blue HDV surfaces and the low-saturation warm gray theme.
fn panel_color([red, green, blue]: [u8; 3]) -> bool {
    blue >= red.saturating_add(12) || red.max(green).max(blue) - red.min(green).min(blue) <= 18
}

/// Finds the widest title-bar seam crossing the OCR title center.
pub(crate) fn title_seam(
    image: &Screenshot,
    title: TitleAnchor,
    unit: u32,
) -> Option<(u32, u32, u32)> {
    let center = u32::midpoint(title.left, title.right);
    (title.bottom..title.bottom.saturating_add(2 * unit).min(image.height))
        .filter_map(|y| {
            let on_seam = |x| {
                let above = image.pixel(x, y.saturating_sub(2));
                let below = image.pixel(x, y);
                above[0].saturating_sub(below[0]) >= 22 && panel_color(below)
            };
            let step = (unit / 4).clamp(1, 4);
            let edge = |columns: &mut dyn Iterator<Item = u32>| {
                columns
                    .scan(0, |gap, x| {
                        *gap = if on_seam(x) { 0 } else { *gap + 1 };
                        (*gap <= 3).then_some((x, *gap))
                    })
                    .filter(|&(_, gap)| gap == 0)
                    .map(|(x, _)| x)
                    .last()
            };
            let left = edge(&mut (0..=center).rev().step_by(step as usize))?;
            let right = edge(&mut (center..image.width).step_by(step as usize))? + 1;
            (left < title.left && right > title.right && right - left > 12 * unit)
                .then_some((left, right, y))
        })
        .max_by_key(|&(left, right, _)| right - left)
}

/// Finds a horizontal boundary supported by the middle two of four pixel probes.
fn strongest_row_edge(image: &Screenshot, probes: &[u32; 4], start: u32, end: u32) -> Option<u32> {
    (start..end)
        .map(|y| {
            let mut differences =
                probes.map(|x| color_distance(image.pixel(x, y - 1), image.pixel(x, y)));
            differences.sort_unstable();
            (differences[1] + differences[2], y)
        })
        .max()
        .filter(|&(strength, _)| strength >= 35)
        .map(|(_, y)| y)
}

/// Sums the absolute differences between corresponding RGB channels.
fn color_distance(a: [u8; 3], b: [u8; 3]) -> u16 {
    a.into_iter()
        .zip(b)
        .map(|(left, right)| u16::from(left.abs_diff(right)))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_erased_ink_from_new_ink() {
        assert_eq!(
            compare_masks(&[0, 0, 255, 255], &[0, 255, 0, 255]),
            (2, 2, 1)
        );
    }

    /// Creates a word on an independent OCR block at the given image position.
    fn word(text: &str, left: u32, top: u32, width: u32) -> OcrWord {
        OcrWord {
            page: 1,
            block: left,
            paragraph: 1,
            line: 1,
            text: text.to_string(),
            left,
            top,
            width,
            height: 12,
            confidence: 90.0,
        }
    }

    #[test]
    fn limits_the_effect_of_an_oversized_title_word_box() {
        let mut hotel = word("Hôtel", 1219, 337, 88);
        hotel.height = 29;
        let mut de = word("de", 1286, 320, 20);
        de.height = 57;
        let mut vente = word("vente", 1315, 342, 59);
        vente.height = 13;

        assert_eq!(
            Rect::from_words(&hotel, &[&de, &vente]),
            Rect {
                left: 1219,
                top: 334,
                right: 1374,
                bottom: 363
            }
        );
    }

    #[test]
    fn folds_accents_case_and_whitespace() {
        assert_eq!(normalize("  HO\u{0302}TEL\tDE\nVENTÉ "), "hotel de vente");
    }

    #[test]
    fn reconstructs_a_title_across_ocr_blocks() -> Result<()> {
        let words = [
            word("vente", 86, 20, 32),
            word("!", 10, 20, 15),
            word("Hôtel", 30, 20, 32),
            word("de", 67, 21, 14),
        ];
        assert_eq!(
            find_title(&words, &[])?,
            TitleAnchor {
                left: 30,
                top: 20,
                right: 118,
                bottom: 33
            }
        );
        Ok(())
    }

    #[test]
    fn reconstructs_a_title_with_overlapping_boxes_on_one_ocr_line() -> Result<()> {
        let words = [
            word("Hôtel", 30, 20, 155),
            word("de", 96, 20, 22),
            word("vente", 127, 20, 58),
        ];
        let line = OcrLine {
            page: 1,
            block: 1,
            paragraph: 1,
            line: 1,
            text: "Hôtel de vente".to_string(),
            words: words.to_vec(),
        };
        assert_eq!(
            find_title(&words, &[line])?,
            TitleAnchor {
                left: 30,
                top: 20,
                right: 185,
                bottom: 32
            }
        );
        Ok(())
    }

    #[test]
    fn accepts_one_ocr_character_error() {
        assert!(find_title(&[word("Hôte1 de vente", 30, 20, 88)], &[]).is_ok());
    }

    #[test]
    fn rejects_missing_or_ambiguous_titles() {
        assert!(find_title(&[word("Inventaire", 30, 20, 60)], &[]).is_err());
        assert!(
            find_title(
                &[
                    word("Hôtel de vente", 30, 20, 88),
                    word("Hôtel de vente", 30, 80, 88),
                ],
                &[]
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_a_title_without_panel_edges() {
        let image = Screenshot {
            width: 200,
            height: 200,
            pixels: vec![[30, 30, 50]; 200 * 200],
        };
        let title = Rect {
            left: 80,
            top: 20,
            right: 120,
            bottom: 30,
        };
        assert!(panel_bounds(&image, title).is_none());
    }

    #[test]
    fn locates_panel_and_sidebar_from_relative_edges() -> Result<()> {
        let mut image = Screenshot {
            width: 240,
            height: 220,
            pixels: vec![[180, 160, 100]; 240 * 220],
        };
        for y in 20..200 {
            for x in 20..220 {
                image.pixels[y * 240 + x] = match y {
                    20..36 => [110, 110, 140],
                    36..50 => [36, 38, 57],
                    127 if (24..70).contains(&x) => [120, 120, 150],
                    123..132 if (32..45).contains(&x) => [38, 40, 57],
                    50..180 if x < 82 => [58, 61, 88],
                    50..180 => [28, 29, 49],
                    180 if x >= 82 => [28, 29, 49],
                    180 => [73, 76, 101],
                    _ => [58, 61, 88],
                };
            }
        }
        let title = Rect {
            left: 100,
            top: 24,
            right: 140,
            bottom: 34,
        };
        let panel = panel_bounds(&image, title)
            .ok_or_else(|| Error::Ocr("synthetic panel was not detected".to_string()))?;
        assert_eq!(
            panel.bounds,
            Rect {
                left: 20,
                top: 20,
                right: 219,
                bottom: 200
            }
        );
        assert_eq!(
            panel.category_region,
            Rect {
                left: 20,
                top: 50,
                right: 82,
                bottom: 180
            }
        );
        Ok(())
    }

    #[test]
    fn clipped_footer_requires_a_shared_transition_at_each_scale() -> Result<()> {
        for (left, top, scale) in [(20, 20, 1), (190, 110, 2)] {
            let width = left + 220 * scale;
            let height = top + 200 * scale;
            let title = Rect {
                left: left + 80 * scale,
                right: left + 120 * scale,
                top: top + 4 * scale,
                bottom: top + 14 * scale,
            };
            let fixture = |footer: bool| {
                Screenshot::fixture(width, height, |x, y| {
                    let outside = [180, 160, 100];
                    if x < left || y < top || x >= left + 200 * scale || y >= top + 180 * scale {
                        return outside;
                    }
                    if x >= title.left && x < title.right && y >= title.top && y < title.bottom {
                        return [255, 255, 255];
                    }
                    let sidebar = x < left + 62 * scale;
                    match (y - top) / scale {
                        0..16 => [110, 110, 140],
                        16..30 => [36, 38, 57],
                        // A bright line in the sidebar alone is not the footer.
                        120..124 | 156..160 if sidebar => [133, 130, 150],
                        160 if sidebar => [76, 76, 101],
                        160.. if footer => [58, 61, 88],
                        _ if sidebar => [58, 61, 88],
                        _ => [28, 29, 49],
                    }
                })
            };
            let image = fixture(true);
            let panel = CachedPanel::new(&image, title, true)?;
            assert!(
                panel.results.bottom.abs_diff(top + 160 * scale) <= (title.bottom - title.top) / 4
            );
            assert!(panel.observe(&image).is_ok());
            assert!(CachedPanel::new(&fixture(false), title, true).is_err());
        }
        Ok(())
    }

    #[test]
    fn icon_filters_do_not_hide_the_persistent_item_divider() -> Result<()> {
        for (left, top, scale) in [(12, 12, 1), (80, 46, 2)] {
            let width = left + 410 * scale;
            let height = top + 410 * scale;
            let title = Rect {
                left: left + 160 * scale,
                right: left + 240 * scale,
                top: top + 5 * scale,
                bottom: top + 14 * scale,
            };
            let fixture = |footer: bool| {
                Screenshot::fixture(width, height, |x, y| {
                    let outside = [180, 160, 100];
                    if x < left || y < top || x >= left + 390 * scale || y >= top + 395 * scale {
                        return outside;
                    }
                    if x >= title.left && x < title.right && y >= title.top && y < title.bottom {
                        return [255, 255, 255];
                    }
                    let (x, y) = ((x - left) / scale, (y - top) / scale);
                    match y {
                        0..18 => [110, 110, 140],
                        18..40 => [36, 38, 57],
                        // An icon covers the normal detector's reference column.
                        135..180 if (20..40).contains(&x) => [48, 51, 83],
                        // Accordion dividers are not shared with the item results.
                        270 | 300 | 330 if x < 125 => [78, 80, 106],
                        370 if footer && x < 125 => [78, 80, 106],
                        370.. if footer => [58, 61, 87],
                        _ if x < 125 => [58, 61, 87],
                        _ if (70..370).contains(&y) && (y - 70) % 38 < 34 && x > 135 => {
                            [42, 44, 75]
                        }
                        _ => [29, 32, 52],
                    }
                })
            };
            let image = fixture(true);
            let panel = CachedPanel::new(&image, title, true)?;
            assert_eq!(panel.results.left, left + 125 * scale);
            assert_eq!(panel.results.bottom, top + 370 * scale);
            assert!(panel.track.is_none());
            assert!(panel.observe(&image).is_ok());
            assert_ne!(
                crate::scan::items::card_rows(&image, panel.results, title.bottom - title.top),
                []
            );
            assert!(CachedPanel::new(&fixture(false), title, true).is_err());
        }
        Ok(())
    }

    #[test]
    fn locates_warm_gray_panel_with_text_above_footer() -> Result<()> {
        let mut image = Screenshot {
            width: 240,
            height: 220,
            pixels: vec![[180, 160, 100]; 240 * 220],
        };
        for y in 20..200 {
            for x in 20..220 {
                image.pixels[y * 240 + x] = match y {
                    20..36 => [145, 86, 148],
                    36..50 => [43, 36, 36],
                    179 if x < 45 => [67, 62, 64],
                    50..180 if x < 60 => [59, 52, 55],
                    50..180 if x < 82 => [61, 56, 55],
                    50..95 if x < 86 => [151, 139, 144],
                    95..180 if x < 86 => [70, 68, 67],
                    50..180 => [35, 29, 29],
                    180 => [88, 83, 82],
                    _ => [56, 51, 50],
                };
            }
        }
        let title = Rect {
            left: 100,
            top: 24,
            right: 140,
            bottom: 34,
        };
        let panel = CachedPanel::new(&image, title, false)?;
        assert_eq!(
            panel.results,
            Rect {
                left: 86,
                top: 50,
                right: 219,
                bottom: 180
            }
        );
        assert_eq!(panel.track.map(|track| track.left), Some(82));
        for y in 50..180 {
            image.pixels[y * 240 + 82..y * 240 + 86].fill([35, 29, 29]);
        }
        assert!(CachedPanel::new(&image, title, false).is_err());
        let items = CachedPanel::new(&image, title, true)?;
        assert!(items.track.is_none());
        assert_eq!(items.results.left, 87);
        assert_eq!(items.results.bottom, 180);
        for y in 60..145 {
            let color = match y {
                60..100 => [74, 62, 74],
                105..145 => [58, 61, 88],
                _ => [35, 29, 29],
            };
            image.pixels[y * 240 + 90..y * 240 + 215].fill(color);
        }
        let rows = crate::scan::items::card_rows(&image, items.results, 10);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].top, rows[1].top), (60, 105));
        Ok(())
    }

    #[test]
    fn locates_the_full_scrollbar_and_identifies_each_end() -> Result<()> {
        let mut image = Screenshot {
            width: 120,
            height: 200,
            pixels: vec![[58, 61, 88]; 120 * 200],
        };
        let region = Rect {
            left: 10,
            top: 65,
            right: 80,
            bottom: 180,
        };
        for (thumb_top, thumb_bottom, at_top, at_bottom) in
            [(30_u16, 75_u16, true, false), (135, 180, false, true)]
        {
            let thumb_rows = usize::from(thumb_top)..usize::from(thumb_bottom);
            for y in 30..180 {
                for x in 80..85 {
                    image.pixels[y * 120 + x] = if thumb_rows.contains(&y) {
                        [142, 141, 184]
                    } else {
                        [68, 71, 97]
                    };
                }
            }

            for y in 90..94 {
                image.pixels[y * 120 + 64] = [95, 98, 124];
            }
            for y in 39..43 {
                image.pixels[y * 120 + 64] = [115, 118, 144];
            }

            let scrollbar = find_scrollbar(&image, region, 20, 16)
                .ok_or_else(|| Error::Ocr("expected a scrollbar".to_string()))?;
            assert_eq!(
                scrollbar.track,
                Rect {
                    left: 80,
                    top: 30,
                    right: 85,
                    bottom: 180
                }
            );
            assert_eq!(
                scrollbar.thumb,
                Rect {
                    left: 80,
                    top: u32::from(thumb_top),
                    right: 85,
                    bottom: u32::from(thumb_bottom),
                }
            );
            assert_eq!((scrollbar.at_top, scrollbar.at_bottom), (at_top, at_bottom));
        }
        Ok(())
    }

    #[test]
    fn maps_upscaled_title_bounds_back_to_the_screenshot() {
        let crop = Rect {
            left: 100,
            top: 200,
            right: 250,
            bottom: 240,
        };
        let text = Rect {
            left: 21,
            top: 7,
            right: 171,
            bottom: 33,
        };
        assert_eq!(
            text.to_screen_rect(crop),
            Rect {
                left: 110,
                top: 203,
                right: 186,
                bottom: 217
            }
        );
    }
}
