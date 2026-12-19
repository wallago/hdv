//! Category checkbox detection and cropped OCR.

use serde::Serialize;

use crate::{
    prelude::*,
    scan::{
        hdv::{Rect, Screenshot, Scrollbar, luminance, normalize},
        ocr,
        types::OcrWord,
    },
};

/// A category label paired with the checkbox in the same row.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Category {
    /// Recognised label.
    pub name: String,
    /// Label bounds in screenshot pixels.
    pub bounds: Rect,
    /// Checkbox bounds in screenshot pixels.
    pub checkbox: Rect,
    /// Checkbox state when visible in the screenshot.
    pub checked: Option<bool>,
    /// Mean confidence of the words in the label.
    pub confidence: f32,
}

/// Scrollbar position measured in the same frame as the categories.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScrollPosition {
    /// Distance from the top of the track to the top of the thumb.
    pub offset: u32,
    /// Whether the thumb is at the top.
    pub at_top: bool,
    /// Whether the thumb is at the bottom.
    pub at_bottom: bool,
}

/// Visible categories and their scrollbar position.
#[derive(Debug)]
pub(crate) struct CategoryPage {
    /// Categories in screenshot order.
    pub categories: Vec<Category>,
    /// Scrollbar position, if visible.
    pub scroll: Option<ScrollPosition>,
    /// Bounds of the category area in the source screenshot.
    pub region: Rect,
}

/// Detects checkbox outlines and reads labels inside the saved sidebar.
pub(crate) async fn recognize(
    image: &Screenshot,
    region: Rect,
    title_height: u32,
    scrollbar: Option<Scrollbar>,
    program: &str,
    language: &str,
) -> Result<CategoryPage> {
    let checkboxes = find_checkboxes(image, region, title_height);
    if checkboxes.is_empty() {
        return Err(Error::Ocr(
            "no category checkbox outlines were found".to_string(),
        ));
    }

    let pgm = image.grayscale_crop(region)?;
    let result = ocr::recognize(program, language, &pgm).await?;
    let categories = checkboxes
        .into_iter()
        .filter_map(|checkbox| {
            let state = checkbox_state(image, checkbox);
            label_for_checkbox(&result.words, region, checkbox, state)
        })
        .collect::<Vec<_>>();
    if categories.is_empty() {
        return Err(Error::Ocr(
            "no labels matched the visible category checkboxes".to_string(),
        ));
    }
    let scroll = scrollbar.map(|bar| ScrollPosition {
        offset: bar.thumb.top.saturating_sub(bar.track.top),
        at_top: bar.at_top,
        at_bottom: bar.at_bottom,
    });
    Ok(CategoryPage {
        categories,
        scroll,
        region,
    })
}

/// Searches the left side of the crop for square checkbox outlines.
fn find_checkboxes(image: &Screenshot, region: Rect, title_height: u32) -> Vec<Rect> {
    let min_size = (title_height / 2).max(5);
    let max_size = (title_height + title_height / 3).min((region.right - region.left) / 4);
    let search_right = region.left + (region.right - region.left) / 4;
    let mut boxes = Vec::<Rect>::new();
    for y in region.top..region.bottom.saturating_sub(min_size) {
        if boxes.last().is_some_and(|previous| y < previous.bottom) {
            continue;
        }
        let found = (region.left..search_right).find_map(|x| {
            (min_size..=max_size).rev().find_map(|size| {
                let rect = Rect {
                    left: x,
                    top: y,
                    right: x + size,
                    bottom: y + size,
                };
                (rect.right <= region.right
                    && rect.bottom <= region.bottom
                    && has_outline(image, rect))
                .then_some(rect)
            })
        });
        if let Some(rect) = found {
            boxes.push(rect);
        }
    }
    boxes
}

/// Requires bright support along all four sides relative to the inner corners.
fn has_outline(image: &Screenshot, rect: Rect) -> bool {
    let right = rect.right - 1;
    let bottom = rect.bottom - 1;
    let corners = [
        (rect.left + 2, rect.top + 2),
        (right - 2, rect.top + 2),
        (rect.left + 2, bottom - 2),
        (right - 2, bottom - 2),
    ];
    let mut inside = corners.map(|(x, y)| luminance(image.pixel(x, y)));
    inside.sort_unstable();
    let threshold = inside[1].saturating_add(32).max(80);
    let bright = |x, y| luminance(image.pixel(x, y)) >= threshold;
    let required = ((rect.right - rect.left - 2) * 3).div_ceil(4) as usize;
    (rect.left + 1..right)
        .filter(|&x| bright(x, rect.top))
        .count()
        >= required
        && (rect.left + 1..right)
            .filter(|&x| bright(x, bottom))
            .count()
            >= required
        && (rect.top + 1..bottom)
            .filter(|&y| bright(rect.left, y))
            .count()
            >= required
        && (rect.top + 1..bottom).filter(|&y| bright(right, y)).count() >= required
}

/// Recognises a yellow check mark or a uniformly dark interior.
fn checkbox_state(image: &Screenshot, rect: Rect) -> Option<bool> {
    let mut yellow = 0;
    let mut dark = 0;
    let mut total = 0;
    for y in rect.top + 2..rect.bottom - 2 {
        for x in rect.left + 2..rect.right - 2 {
            let pixel = image.pixel(x, y);
            yellow += u32::from(
                pixel[0] >= 100
                    && pixel[1] >= 100
                    && pixel[0].min(pixel[1]).saturating_sub(pixel[2]) >= 40,
            );
            dark += u32::from(luminance(pixel) < 70);
            total += 1;
        }
    }
    if yellow >= 3 {
        Some(true)
    } else if dark * 10 >= total * 9 {
        Some(false)
    } else {
        None
    }
}

/// Groups OCR words to the right of a checkbox in screenshot coordinates.
fn label_for_checkbox(
    words: &[OcrWord],
    crop: Rect,
    checkbox: Rect,
    checked: Option<bool>,
) -> Option<Category> {
    let mut label = words
        .iter()
        .filter(|word| {
            word.width > 0 && word.height > 0 && word.text.chars().any(char::is_alphanumeric)
        })
        .map(|word| {
            let bounds = Rect {
                left: word.left,
                top: word.top,
                right: word.left.saturating_add(word.width),
                bottom: word.top.saturating_add(word.height),
            }
            .to_screen_rect(crop);
            (word, bounds)
        })
        .filter(|(_, bounds)| {
            let center_y = u32::midpoint(bounds.top, bounds.bottom);
            bounds.left >= checkbox.right
                && bounds.right <= crop.right
                && (checkbox.top..checkbox.bottom).contains(&center_y)
        })
        .collect::<Vec<_>>();
    label.sort_by_key(|(_, bounds)| bounds.left);
    let (_, mut bounds) = *label.first()?;
    let mut name = Vec::new();
    let mut confidence = 0.0;
    for (word, word_bounds) in label {
        name.push(word.text.as_str());
        confidence += word.confidence;
        bounds.top = bounds.top.min(word_bounds.top);
        bounds.right = bounds.right.max(word_bounds.right);
        bounds.bottom = bounds.bottom.max(word_bounds.bottom);
    }
    let count = u16::try_from(name.len()).ok()?;
    let name = name.join(" ");
    let normalized = normalize(&name);
    if normalized == "categories"
        || normalized.starts_with("categories de res")
        || normalized.starts_with("de ressou")
    {
        return None;
    }
    Some(Category {
        name,
        bounds,
        checkbox,
        checked,
        confidence: confidence / f32::from(count),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_the_category_header_even_with_a_checkbox_candidate() {
        let crop = Rect {
            left: 100,
            top: 200,
            right: 350,
            bottom: 400,
        };
        let checkbox = Rect {
            left: 110,
            top: 220,
            right: 126,
            bottom: 236,
        };
        let words = [
            word("CATÉGORIES", 70, 43, 82),
            word("DE", 158, 43, 18),
            word("RESSOU…", 182, 43, 70),
        ];

        assert!(label_for_checkbox(&words, crop, checkbox, Some(false)).is_none());
        assert!(label_for_checkbox(&words[..1], crop, checkbox, Some(false)).is_none());

        let fragment = [word("DE", 158, 43, 18), word("RESSOU...", 182, 43, 70)];
        assert!(label_for_checkbox(&fragment, crop, checkbox, Some(false)).is_none());
    }

    /// Creates a word in the upscaled OCR crop.
    fn word(text: &str, left: u32, top: u32, width: u32) -> OcrWord {
        OcrWord {
            page: 1,
            block: 1,
            paragraph: 1,
            line: 1,
            text: text.to_string(),
            left,
            top,
            width,
            height: 20,
            confidence: 90.0,
        }
    }

    #[test]
    fn joins_words_next_to_the_checkbox_and_maps_crop_coordinates() -> Result<()> {
        let crop = Rect {
            left: 100,
            top: 200,
            right: 350,
            bottom: 400,
        };
        let checkbox = Rect {
            left: 110,
            top: 220,
            right: 126,
            bottom: 236,
        };
        let words = [
            word("[", 20, 42, 30),
            word("carte", 216, 43, 56),
            word("Fragment", 70, 43, 96),
            word("de", 176, 43, 30),
            word("Fruit", 70, 86, 50),
        ];

        let category = label_for_checkbox(&words, crop, checkbox, Some(false))
            .ok_or_else(|| Error::Ocr("expected a category label".to_string()))?;
        assert_eq!(category.name, "Fragment de carte");
        assert_eq!(
            category.bounds,
            Rect {
                left: 135,
                top: 221,
                right: 236,
                bottom: 232
            }
        );
        assert_eq!(category.checkbox, checkbox);
        assert_eq!(category.checked, Some(false));
        Ok(())
    }
}
