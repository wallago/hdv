//! Bounded traversal of the live category interface.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::{
    prelude::*,
    scan::{
        categories::{Category, CategoryPage, ScrollPosition},
        hdv::{Rect, normalize},
        pointer::Direction,
    },
};

/// Maximum scroll requests in each direction during one traversal.
const MAX_STEPS: usize = 64;

/// Maximum clicks permitted before the next scroll.
const MAX_CLICKS_PER_PAGE: usize = 64;

/// Supplies a fresh observation after each scroll.
pub(crate) trait CategoryInterface {
    /// Captures and recognises the current HDV view.
    async fn observe(&mut self) -> Result<CategoryPage>;

    /// Scrolls inside the last observed category panel.
    async fn scroll(&mut self, direction: Direction) -> Result<()>;

    /// Clicks a checkbox in the last observed frame.
    async fn click(&mut self, checkbox: Rect) -> Result<()>;
}

/// Why the scan stopped.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Stop {
    /// Reached the bottom with verified selections and overlapping pages.
    ReachedBottom,
    /// The initial frame had no recognised scrollbar.
    UnknownStart,
    /// A later frame had no recognised scrollbar.
    LostScrollbar,
    /// The scrollbar did not move in the requested direction.
    NoScrollProgress,
    /// Consecutive downward observations shared no category labels.
    NoPageOverlap,
    /// At least one visible checkbox could not be confirmed checked.
    SelectionUnverified,
    /// The viewport changed or a category disappeared during verification.
    PageChangedDuringSelection,
    /// The scan exhausted its scroll request budget.
    PageLimit,
}

/// Ordered categories and the reason the scan stopped.
#[derive(Debug, Serialize)]
pub(crate) struct Report {
    /// Latest observation of each normalized category, in discovery order.
    pub categories: Vec<Category>,
    /// Category labels for which a click was sent successfully.
    pub selection_attempts: Vec<String>,
    /// Reason the scan finished or returned partial results.
    pub stop: Stop,
}

impl Report {
    /// Creates a report for an early stop before a confirmed start.
    fn empty(stop: Stop) -> Self {
        Self {
            categories: Vec::new(),
            selection_attempts: Vec::new(),
            stop,
        }
    }

    /// Returns the accumulated report with its final stop reason.
    fn stopped(mut self, stop: Stop) -> Self {
        self.stop = stop;
        self
    }
}

/// Scans to the bottom, rewinding first when requested.
pub(crate) async fn scan(interface: &mut impl CategoryInterface, top: bool) -> Result<Report> {
    let mut page = interface.observe().await?;
    if top && let Some(stop) = seek_top(interface, &mut page).await? {
        return Ok(Report::empty(stop));
    }

    let mut previous_keys = HashSet::new();
    let mut indices = HashMap::new();
    let mut report = Report::empty(Stop::PageLimit);
    for step in 0..=MAX_STEPS {
        let keys: HashSet<_> = page
            .categories
            .iter()
            .map(|cat| normalize(&cat.name))
            .collect();
        let Some(position) = page.scroll else {
            return Ok(report.stopped(Stop::LostScrollbar));
        };
        let overlap_missing = step != 0 && previous_keys.is_disjoint(&keys);
        if overlap_missing && !position.at_bottom {
            return Ok(report.stopped(Stop::NoPageOverlap));
        }
        let visible_names = page
            .categories
            .iter()
            .map(|category| {
                let mark = match category.checked {
                    Some(true) => 'x',
                    Some(false) => ' ',
                    None => '?',
                };
                format!("[{mark}] {}", category.name)
            })
            .collect::<Vec<_>>()
            .join("\n");
        tracing::info!("New category page\n{visible_names}");
        let selection_stop = verify_page_selection(
            interface,
            &mut page,
            position,
            &mut report.selection_attempts,
        )
        .await?;
        if selection_stop.is_none() && !overlap_missing && !position.at_bottom && step < MAX_STEPS {
            let checked_names = page
                .categories
                .iter()
                .map(|category| format!("[x] {}", category.name))
                .collect::<Vec<_>>()
                .join("\n");
            tracing::info!("Category selections verified before scrolling\n{checked_names}");
        }
        previous_keys = keys;
        for category in page.categories {
            let key = normalize(&category.name);
            if let Some(&index) = indices.get(&key) {
                report.categories[index] = category;
            } else {
                indices.insert(key, report.categories.len());
                report.categories.push(category);
            }
        }
        if let Some(stop) = selection_stop {
            return Ok(report.stopped(stop));
        }
        if overlap_missing {
            return Ok(report.stopped(Stop::NoPageOverlap));
        }
        if position.at_bottom {
            return Ok(report.stopped(Stop::ReachedBottom));
        }
        if step == MAX_STEPS {
            break;
        }

        interface.scroll(Direction::Down).await?;
        page = interface.observe().await?;
        if let Some(stop) = validate_move(position, page.scroll, Direction::Down) {
            return Ok(report.stopped(stop));
        }
    }

    Ok(report)
}

/// Verifies a whole batch in one capture and retries any remaining unchecked boxes once.
async fn verify_page_selection(
    interface: &mut impl CategoryInterface,
    page: &mut CategoryPage,
    position: ScrollPosition,
    attempts: &mut Vec<String>,
) -> Result<Option<Stop>> {
    for _ in 0..2 {
        if page
            .categories
            .iter()
            .all(|category| category.checked == Some(true))
        {
            return Ok(None);
        }

        select_page(interface, page, attempts).await?;
        let next = interface.observe().await?;
        let same_position = next.scroll.is_some_and(|current| {
            current.offset.abs_diff(position.offset) <= 3
                && current.at_top == position.at_top
                && current.at_bottom == position.at_bottom
        });
        if !same_position {
            tracing::debug!(before = ?position, after = ?next.scroll, "Scrollbar changed during selection");
            return Ok(Some(Stop::PageChangedDuringSelection));
        }

        for category in &page.categories {
            let before = category.checkbox;
            let found = next.categories.iter().any(|current| {
                let after = current.checkbox;
                before.left.abs_diff(after.left) <= 3
                    && before.top.abs_diff(after.top) <= 3
                    && before.right.abs_diff(after.right) <= 3
                    && before.bottom.abs_diff(after.bottom) <= 3
            });
            if !found {
                tracing::debug!(
                    category = %category.name,
                    checkbox = ?before,
                    "Checkbox position could not be matched during selection"
                );
                return Ok(Some(Stop::PageChangedDuringSelection));
            }
        }

        *page = next;
    }

    let unverified = page
        .categories
        .iter()
        .any(|category| category.checked != Some(true));
    Ok(unverified.then_some(Stop::SelectionUnverified))
}

/// Clicks the visibly unchecked boxes from the same observation.
async fn select_page(
    interface: &mut impl CategoryInterface,
    page: &CategoryPage,
    attempts: &mut Vec<String>,
) -> Result<()> {
    let mut clicked = HashSet::new();
    for category in page
        .categories
        .iter()
        .filter(|category| category.checked == Some(false))
    {
        if !clicked.insert(normalize(&category.name)) {
            continue;
        }
        if clicked.len() > MAX_CLICKS_PER_PAGE {
            return Err(Error::Ocr(
                "too many unchecked categories in one frame".to_string(),
            ));
        }
        tracing::info!("Select category: {}", category.name);
        tracing::debug!(
            category = %category.name,
            checkbox = ?category.checkbox,
            "Selecting category from the current frame"
        );
        interface.click(category.checkbox).await?;
        attempts.push(category.name.clone());
    }
    Ok(())
}

/// Sends an upward scroll and confirms the top in a fresh observation.
async fn seek_top(
    interface: &mut impl CategoryInterface,
    page: &mut CategoryPage,
) -> Result<Option<Stop>> {
    let Some(mut position) = page.scroll else {
        return Ok(Some(Stop::UnknownStart));
    };
    for _ in 0..MAX_STEPS {
        interface.scroll(Direction::Up).await?;
        *page = interface.observe().await?;
        let Some(next) = page.scroll else {
            return Ok(Some(Stop::LostScrollbar));
        };
        if next.at_top {
            return Ok(None);
        }
        if let Some(stop) = validate_move(position, Some(next), Direction::Up) {
            return Ok(Some(stop));
        }
        position = next;
    }

    Ok(Some(Stop::PageLimit))
}

/// Validates the movement of the thumb after one scroll request.
fn validate_move(
    previous: ScrollPosition,
    next: Option<ScrollPosition>,
    direction: Direction,
) -> Option<Stop> {
    let Some(next) = next else {
        return Some(Stop::LostScrollbar);
    };
    let moved = match direction {
        Direction::Up => next.offset < previous.offset || (next.at_top && !previous.at_top),
        Direction::Down => next.offset > previous.offset || (next.at_bottom && !previous.at_bottom),
    };
    (!moved).then_some(Stop::NoScrollProgress)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        future::{Future, ready},
    };

    use super::*;
    /// Recorded requests issued to the mock.
    #[derive(Debug, Eq, PartialEq)]
    enum Input {
        /// A wheel event.
        Scroll(Direction),
        /// A checkbox click.
        Click(Rect),
    }

    /// A wheel event reveals one fresh scripted capture.
    struct Mock {
        /// Observations in the order they become visible.
        frames: VecDeque<Result<CategoryPage>>,
        /// Input requests in execution order.
        input: Vec<Input>,
    }

    impl CategoryInterface for Mock {
        fn observe(&mut self) -> impl Future<Output = Result<CategoryPage>> {
            ready(
                self.frames.pop_front().unwrap_or_else(|| {
                    Err(Error::Ocr("HDV panel is no longer visible".to_string()))
                }),
            )
        }

        fn scroll(&mut self, direction: Direction) -> impl Future<Output = Result<()>> {
            self.input.push(Input::Scroll(direction));
            ready(Ok(()))
        }

        fn click(&mut self, checkbox: Rect) -> impl Future<Output = Result<()>> {
            self.input.push(Input::Click(checkbox));
            ready(Ok(()))
        }
    }

    /// Creates a capture with known labels and thumb position.
    fn page(names: &[&str], offset: u32, at_bottom: bool) -> CategoryPage {
        let bounds = Rect {
            left: 10,
            top: 20,
            right: 30,
            bottom: 40,
        };
        CategoryPage {
            categories: names
                .iter()
                .map(|name| Category {
                    name: (*name).to_string(),
                    bounds,
                    checkbox: bounds,
                    checked: Some(true),
                    confidence: 90.0,
                })
                .collect(),
            scroll: Some(ScrollPosition {
                offset,
                at_top: offset == 0,
                at_bottom,
            }),
            region: bounds,
        }
    }

    #[tokio::test]
    async fn seeks_the_top_then_visits_overlapping_pages_once() -> Result<()> {
        let mut interface = Mock {
            frames: [
                Ok(page(&["Écorce", "Fruit"], 20, false)),
                Ok(page(&["Aile", "Écorce"], 0, false)),
                Ok(page(&[" ecorce ", "Fruit"], 20, true)),
            ]
            .into(),
            input: Vec::new(),
        };
        let report = scan(&mut interface, true).await?;
        let names = report
            .categories
            .iter()
            .map(|cat| cat.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["Aile", " ecorce ", "Fruit"]);
        assert_eq!(report.stop, Stop::ReachedBottom);
        assert_eq!(
            interface.input,
            [Input::Scroll(Direction::Up), Input::Scroll(Direction::Down)]
        );
        Ok(())
    }

    #[tokio::test]
    async fn starts_at_the_current_page_without_rewinding() -> Result<()> {
        let mut interface = Mock {
            frames: [
                Ok(page(&["Écorce", "Fruit"], 20, false)),
                Ok(page(&["Fruit", "Galet"], 40, true)),
            ]
            .into(),
            input: Vec::new(),
        };
        let report = scan(&mut interface, false).await?;
        let names = report
            .categories
            .iter()
            .map(|cat| cat.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["Écorce", "Fruit", "Galet"]);
        assert_eq!(report.stop, Stop::ReachedBottom);
        assert_eq!(interface.input, [Input::Scroll(Direction::Down)]);
        Ok(())
    }

    #[tokio::test]
    async fn stops_on_a_stalled_thumb_or_missing_overlap() -> Result<()> {
        for (next, expected) in [
            (page(&["Aile"], 0, false), Stop::NoScrollProgress),
            (page(&["Fruit"], 20, false), Stop::NoPageOverlap),
        ] {
            let mut interface = Mock {
                frames: [
                    Ok(page(&["Aile"], 0, false)),
                    Ok(page(&["Aile"], 0, false)),
                    Ok(next),
                ]
                .into(),
                input: Vec::new(),
            };
            let report = scan(&mut interface, true).await?;
            assert_eq!(report.stop, expected);
            assert_eq!(report.categories.len(), 1);
            assert_eq!(
                interface.input,
                [Input::Scroll(Direction::Up), Input::Scroll(Direction::Down)]
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn aborts_if_the_panel_disappears_after_scrolling() {
        let mut interface = Mock {
            frames: [
                Ok(page(&["Aile"], 0, false)),
                Ok(page(&["Aile"], 0, false)),
                Err(Error::Ocr("HDV panel is no longer visible".to_string())),
            ]
            .into(),
            input: Vec::new(),
        };
        let result = scan(&mut interface, true).await;
        assert!(result.is_err_and(|error| error.to_string().contains("HDV panel")));
        assert_eq!(
            interface.input,
            [Input::Scroll(Direction::Up), Input::Scroll(Direction::Down)]
        );
    }

    #[tokio::test]
    async fn verifies_batches_before_scrolling_and_retries_the_bottom_page() -> Result<()> {
        let names = ["Aile", "Alliage"];
        let mut initial = page(&names, 0, false);
        initial.categories[0].checked = Some(false);
        initial.categories[1].checked = Some(false);
        initial.categories[1].checkbox.top += 10;
        initial.categories[1].checkbox.bottom += 10;
        let first = initial.categories[0].checkbox;
        let second = initial.categories[1].checkbox;
        let mut verified = page(&names, 0, false);
        verified.categories[1].checkbox = second;

        let bottom_names = ["Alliage", "Fleur"];
        let mut bottom = page(&bottom_names, 24, true);
        bottom.categories[1].checked = Some(false);
        let last = bottom.categories[1].checkbox;
        let mut bottom_retry = page(&bottom_names, 24, true);
        bottom_retry.categories[1].checked = Some(false);

        let mut interface = Mock {
            frames: [
                Ok(page(&names, 0, false)),
                Ok(initial),
                Ok(verified),
                Ok(bottom),
                Ok(bottom_retry),
                Ok(page(&bottom_names, 24, true)),
            ]
            .into(),
            input: Vec::new(),
        };

        let report = scan(&mut interface, true).await?;
        assert_eq!(report.stop, Stop::ReachedBottom);
        assert_eq!(
            report.selection_attempts,
            ["Aile", "Alliage", "Fleur", "Fleur"]
        );
        assert!(
            report
                .categories
                .iter()
                .all(|category| category.checked == Some(true))
        );
        assert_eq!(
            interface.input,
            [
                Input::Scroll(Direction::Up),
                Input::Click(first),
                Input::Click(second),
                Input::Scroll(Direction::Down),
                Input::Click(last),
                Input::Click(last),
            ]
        );
        assert!(interface.frames.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn verifies_the_bottom_even_if_the_last_scroll_skipped_overlap() -> Result<()> {
        let mut bottom = page(&["Fleur"], 24, true);
        bottom.categories[0].checked = Some(false);
        let last = bottom.categories[0].checkbox;
        let mut interface = Mock {
            frames: [
                Ok(page(&["Aile"], 0, false)),
                Ok(page(&["Aile"], 0, false)),
                Ok(bottom),
                Ok(page(&["Fleur"], 24, true)),
            ]
            .into(),
            input: Vec::new(),
        };

        let report = scan(&mut interface, true).await?;
        assert_eq!(report.stop, Stop::NoPageOverlap);
        assert_eq!(report.selection_attempts, ["Fleur"]);
        assert_eq!(report.categories[1].checked, Some(true));
        assert_eq!(
            interface.input,
            [
                Input::Scroll(Direction::Up),
                Input::Scroll(Direction::Down),
                Input::Click(last)
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn verifies_a_checkbox_when_its_ocr_label_changes() -> Result<()> {
        let mut initial = page(&["Œil"], 0, true);
        initial.categories[0].checked = Some(false);
        let checkbox = initial.categories[0].checkbox;
        let mut interface = Mock {
            frames: [
                Ok(page(&["Œil"], 0, true)),
                Ok(initial),
                Ok(page(&["il"], 0, true)),
            ]
            .into(),
            input: Vec::new(),
        };

        let report = scan(&mut interface, true).await?;
        assert_eq!(report.stop, Stop::ReachedBottom);
        assert_eq!(report.categories[0].checked, Some(true));
        assert_eq!(report.selection_attempts, ["Œil"]);
        assert_eq!(
            interface.input,
            [Input::Scroll(Direction::Up), Input::Click(checkbox)]
        );
        Ok(())
    }

    #[tokio::test]
    async fn does_not_scroll_past_an_unreadable_checkbox() -> Result<()> {
        let mut unreadable = page(&["Aile"], 0, false);
        unreadable.categories[0].checked = None;
        let mut interface = Mock {
            frames: [
                Ok(page(&["Aile"], 0, false)),
                Ok(page(&["Aile"], 0, false)),
                Ok(page(&["Aile"], 0, false)),
            ]
            .into(),
            input: Vec::new(),
        };
        interface.frames[1] = Ok(page(&["Aile"], 0, false));
        for index in 1..=2 {
            if let Some(Ok(frame)) = interface.frames.get_mut(index) {
                frame.categories[0].checked = None;
            }
        }
        interface.frames.push_back(Ok(unreadable));

        let report = scan(&mut interface, true).await?;
        assert_eq!(report.stop, Stop::SelectionUnverified);
        assert_eq!(report.categories[0].checked, None);
        assert_eq!(interface.input, [Input::Scroll(Direction::Up)]);
        Ok(())
    }
}
