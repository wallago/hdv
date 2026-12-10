//! Locates the market title in full-image OCR.

use crate::{
    prelude::*,
    scan::types::OcrWord,
};

/// Raw screenshot coordinates of the market title.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TitleAnchor {
    /// Left edge in screenshot pixels.
    pub left: u32,
    /// Top edge in screenshot pixels.
    pub top: u32,
    /// Right edge in screenshot pixels, exclusive.
    pub right: u32,
    /// Bottom edge in screenshot pixels, exclusive.
    pub bottom: u32,
}

impl TitleAnchor {
    /// Returns the union of the first word and every subsequent word.
    fn from_words(first: &OcrWord, rest: &[&OcrWord]) -> Self {
        let mut bounds = Self {
            left: first.left,
            top: first.top,
            right: first.left.saturating_add(first.width),
            bottom: first.top.saturating_add(first.height),
        };
        for word in rest {
            bounds.top = bounds.top.min(word.top);
            bounds.right = bounds.right.max(word.left.saturating_add(word.width));
            bounds.bottom = bounds.bottom.max(word.top.saturating_add(word.height));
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

/// Locates the unique best title match by the words' visual positions.
pub(crate) fn find_title(words: &[OcrWord]) -> Result<TitleAnchor> {
    let mut ordered: Vec<_> = words
        .iter()
        .filter(|word| word.width > 0 && word.height > 0)
        .collect();
    ordered.sort_by_key(|word| (word.page, word.left, word.top));

    let mut exact = Vec::new();
    let mut approximate = Vec::new();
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
            if text.chars().count() > "hoteldev ente".replace(' ', "").len() {
                break;
            }
        }
        record_match(first, &[], &title_letters(&first.text), &mut exact, &mut approximate);
    }

    let best = if exact.is_empty() { approximate } else { exact };
    match best.as_slice() {
        [anchor] => Ok(*anchor),
        [] => Err(Error::Ocr("could not locate the Hôtel de vente title".to_string())),
        _ => Err(Error::Ocr("found multiple Hôtel de vente title matches".to_string())),
    }
}

/// Extracts title letters and digits independently of OCR word boundaries.
fn title_letters(text: &str) -> String {
    normalize(text).chars().filter(|character| character.is_alphanumeric()).collect()
}

/// Checks that the two word boxes overlap vertically by at least half the shorter word.
fn same_visual_row(first: &OcrWord, next: &OcrWord) -> bool {
    let bottom = first.top.saturating_add(first.height).min(next.top.saturating_add(next.height));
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
    const TITLE: &str = "hoteldev ente";
    let target: Vec<_> = TITLE.chars().filter(|character| !character.is_whitespace()).collect();
    let candidate: Vec<_> = text.chars().collect();
    let matches = if candidate == target {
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
    let (short, long) = if left.len() <= right.len() { (left, right) } else { (right, left) };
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn folds_accents_case_and_whitespace() {
        assert_eq!(normalize("  HO\u{0302}TEL\tDE\nVENTÉ "), "hotel de vente");
    }

    #[test]
    fn reconstructs_a_title_across_ocr_blocks() -> Result<()> {
        let words = [
            word("vente", 86, 20, 32),
            word("Hôtel", 30, 20, 32),
            word("de", 67, 21, 14),
        ];
        assert_eq!(
            find_title(&words)?,
            TitleAnchor { left: 30, top: 20, right: 118, bottom: 33 }
        );
        Ok(())
    }

    #[test]
    fn accepts_one_ocr_character_error() {
        assert!(find_title(&[word("Hôte1 de vente", 30, 20, 88)]).is_ok());
    }

    #[test]
    fn rejects_missing_or_ambiguous_titles() {
        assert!(find_title(&[word("Inventaire", 30, 20, 60)]).is_err());
        assert!(find_title(&[
            word("Hôtel de vente", 30, 20, 88),
            word("Hôtel de vente", 30, 80, 88),
        ]).is_err());
    }
}
