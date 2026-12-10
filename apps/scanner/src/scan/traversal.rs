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
    /// Confirmed both ends and observed overlapping pages in between.
    ReachedBottom,
    /// The initial frame had no recognised scrollbar.
    UnknownStart,
    /// A later frame had no recognised scrollbar.
    LostScrollbar,
    /// The scrollbar did not move in the requested direction.
    NoScrollProgress,
    /// Consecutive downward observations shared no category labels.
    NoPageOverlap,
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
        Self { categories: Vec::new(), selection_attempts: Vec::new(), stop }
    }

    /// Returns the accumulated report with its final stop reason.
    fn stopped(mut self, stop: Stop) -> Self {
        self.stop = stop;
        self
    }
}

/// Finds the top, then scans to the bottom using fresh live observations.
pub(crate) async fn scan(interface: &mut impl CategoryInterface) -> Result<Report> {
    let mut page = interface.observe().await?;
    if let Some(stop) = seek_top(interface, &mut page).await? {
        return Ok(Report::empty(stop));
    }

    let mut previous_keys = HashSet::new();
    let mut indices = HashMap::new();
    let mut report = Report::empty(Stop::PageLimit);
    for step in 0..=MAX_STEPS {
        let keys: HashSet<_> = page.categories.iter().map(|cat| normalize(&cat.name)).collect();
        if step != 0 && previous_keys.is_disjoint(&keys) {
            return Ok(report.stopped(Stop::NoPageOverlap));
        }
        let Some(position) = page.scroll else {
            return Ok(report.stopped(Stop::LostScrollbar));
        };
        select_page(interface, &page, &mut report.selection_attempts).await?;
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

/// Clicks the visibly unchecked boxes from the same observation.
async fn select_page(
    interface: &mut impl CategoryInterface,
    page: &CategoryPage,
    attempts: &mut Vec<String>,
) -> Result<()> {
    let repeat_first = attempts.is_empty();
    let mut first = None;
    let mut clicked = HashSet::new();
    for category in page.categories.iter().filter(|category| category.checked == Some(false)) {
        if !clicked.insert(normalize(&category.name)) {
            continue;
        }
        if clicked.len() > MAX_CLICKS_PER_PAGE {
            return Err(Error::Ocr("too many unchecked categories in one frame".to_string()));
        }
        tracing::debug!(
            category = %category.name,
            checkbox = ?category.checkbox,
            "Selecting category from the current frame"
        );
        interface.click(category.checkbox).await?;
        attempts.push(category.name.clone());
        if repeat_first && clicked.len() == 1 {
            first = Some(category);
        }
        if clicked.len() == 2 && let Some(category) = first.take() {
            tracing::debug!(category = %category.name, "Clicking the first category again");
            interface.click(category.checkbox).await?;
            attempts.push(category.name.clone());
        }
    }
    Ok(())
}

/// Scrolls upward until the first page is confirmed.
async fn seek_top(
    interface: &mut impl CategoryInterface,
    page: &mut CategoryPage,
) -> Result<Option<Stop>> {
    let Some(mut position) = page.scroll else {
        return Ok(Some(Stop::UnknownStart));
    };
    for _ in 0..MAX_STEPS {
        if position.at_top {
            return Ok(None);
        }

        interface.scroll(Direction::Up).await?;
        *page = interface.observe().await?;
        if let Some(stop) = validate_move(position, page.scroll, Direction::Up) {
            return Ok(Some(stop));
        }
        let Some(next) = page.scroll else {
            return Ok(Some(Stop::LostScrollbar));
        };
        position = next;
    }

    Ok((!position.at_top).then_some(Stop::PageLimit))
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
    use std::{collections::VecDeque, future::{Future, ready}};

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
            ready(self.frames.pop_front().unwrap_or_else(|| {
                Err(Error::Ocr("HDV panel is no longer visible".to_string()))
            }))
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
        let bounds = Rect { left: 10, top: 20, right: 30, bottom: 40 };
        CategoryPage {
            categories: names.iter().map(|name| Category {
                name: (*name).to_string(),
                bounds,
                checkbox: bounds,
                checked: Some(true),
                confidence: 90.0,
            }).collect(),
            scroll: Some(ScrollPosition { offset, at_top: offset == 0, at_bottom }),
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
            ].into(),
            input: Vec::new(),
        };
        let report = scan(&mut interface).await?;
        let names = report.categories.iter().map(|cat| cat.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names, ["Aile", " ecorce ", "Fruit"]);
        assert_eq!(report.stop, Stop::ReachedBottom);
        assert_eq!(interface.input, [Input::Scroll(Direction::Up), Input::Scroll(Direction::Down)]);
        Ok(())
    }

    #[tokio::test]
    async fn stops_on_a_stalled_thumb_or_missing_overlap() -> Result<()> {
        for (next, expected) in [
            (page(&["Aile"], 0, false), Stop::NoScrollProgress),
            (page(&["Fruit"], 20, true), Stop::NoPageOverlap),
        ] {
            let mut interface = Mock {
                frames: [Ok(page(&["Aile"], 0, false)), Ok(next)].into(),
                input: Vec::new(),
            };
            let report = scan(&mut interface).await?;
            assert_eq!(report.stop, expected);
            assert_eq!(report.categories.len(), 1);
            assert_eq!(interface.input, [Input::Scroll(Direction::Down)]);
        }
        Ok(())
    }

    #[tokio::test]
    async fn aborts_if_the_panel_disappears_after_scrolling() {
        let mut interface = Mock {
            frames: [
                Ok(page(&["Aile"], 0, false)),
                Err(Error::Ocr("HDV panel is no longer visible".to_string())),
            ].into(),
            input: Vec::new(),
        };
        let result = scan(&mut interface).await;
        assert!(result.is_err_and(|error| error.to_string().contains("HDV panel")));
        assert_eq!(interface.input, [Input::Scroll(Direction::Down)]);
    }

    #[tokio::test]
    async fn clicks_unchecked_boxes_without_capturing_until_after_scroll() -> Result<()> {
        let names = ["Aile", "Alliage", "Bois", "Cuir", "Fleur"];
        let mut initial = page(&names, 0, false);
        initial.categories[0].checked = Some(false);
        initial.categories[1].checked = Some(false);
        initial.categories[1].checkbox.top += 10;
        initial.categories[1].checkbox.bottom += 10;
        initial.categories[3].checked = None;
        initial.categories[4].checked = Some(false);
        initial.categories[4].checkbox.top += 20;
        initial.categories[4].checkbox.bottom += 20;
        let first = initial.categories[0].checkbox;
        let second = initial.categories[1].checkbox;
        let third = initial.categories[4].checkbox;

        let mut next = page(&["Alliage", "Bois", "Cuir"], 24, true);
        next.categories[2].checked = None;
        let mut interface = Mock {
            frames: [Ok(initial), Ok(next)].into(),
            input: Vec::new(),
        };

        let report = scan(&mut interface).await?;
        assert_eq!(report.stop, Stop::ReachedBottom);
        assert_eq!(report.selection_attempts, ["Aile", "Alliage", "Aile", "Fleur"]);
        assert_eq!(report.categories[0].checked, Some(false));
        assert_eq!(report.categories[1].checked, Some(true));
        assert_eq!(report.categories[3].checked, None);
        assert_eq!(
            interface.input,
            [
                Input::Click(first),
                Input::Click(second),
                Input::Click(first),
                Input::Click(third),
                Input::Scroll(Direction::Down),
            ]
        );
        assert!(interface.frames.is_empty());
        Ok(())
    }
}
