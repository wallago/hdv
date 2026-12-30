//! Main application.

mod checkpoint;

use std::{collections::HashSet, time::Duration};

use crate::{args::Args, config::Config, prelude::*, scan};

/// Runs Niri discovery or scans the live HDV categories on a named output.
pub(crate) async fn run(args: &Args, config: Config) -> Result<()> {
    if args.list_outputs {
        return scan::capture::list_outputs(&args.niri_tool).await;
    }
    if args.list_windows {
        return scan::capture::list_windows(&args.niri_tool).await;
    }

    if !args.scan_items && !args.check_categories {
        return Err(Error::Input(
            "Choose --scan-item or --check-categories".into(),
        ));
    }
    let output = args.output.as_deref().unwrap_or("auto");
    if std::env::var_os("HDV_SESSION").is_none() {
        return scan_live(args, output, config).await;
    }
    let terminal = scan::focus::session_terminal(&args.niri_tool, output).await;
    let result = scan_live(args, output, config).await;
    if let Err(error) = scan::focus::restore(&args.niri_tool, output, terminal).await {
        tracing::warn!(%error, "Could not return to the HDV terminal");
    }
    result
}

/// Run the scan after the selected game gains focus.
#[allow(clippy::print_stdout)]
async fn scan_live(args: &Args, output: &str, config: Config) -> Result<()> {
    tracing::info!(?config, "Scanner timing and scrolling");
    let game = scan::focus::wait_for_game(&args.niri_tool, output, args.window_id).await?;
    let mut interface = LiveCategoryInterface {
        args,
        config,
        output: &game.output,
        game: &game,
        target: None,
        panel: None,
        click_index: 0,
    };
    if args.scan_items {
        return print_visible_items(&interface).await;
    }
    let report = scan::traversal::scan(&mut interface, args.top).await?;

    for category in report.categories {
        println!("{}", category.name);
    }
    let stop = serde_json::to_value(report.stop)
        .map_err(|error| Error::Ocr(format!("could not encode stop reason: {error}")))?;
    println!(
        "Category scan ended ({})",
        stop.as_str().unwrap_or_default()
    );
    Ok(())
}

/// Locate the results and optionally rewind the list.
async fn prepare_results(
    interface: &LiveCategoryInterface<'_>,
) -> Result<(
    scan::hdv::Screenshot,
    scan::hdv::CachedPanel,
    scan::pointer::Target,
)> {
    let args = interface.args;
    let png = scan::capture::capture_output(&args.capture_tool, interface.output).await?;
    let mut image = scan::hdv::Screenshot::decode(&png)?;
    let panel = interface.locate_initial_panel(&image, &png).await?;
    let region = panel.results;
    let wheel_target = scan::pointer::Target {
        point: (
            u32::midpoint(region.left, region.right),
            u32::midpoint(region.top, region.bottom),
        ),
        pixels: image.dimensions(),
    };
    if args.top {
        let mut at_top = false;
        for _ in 0..256 {
            let (next, moved) =
                advance_item_results(interface, &panel, &wheel_target, &image, true).await?;
            image = next;
            if !moved {
                at_top = true;
                break;
            }
        }
        if !at_top {
            return Err(Error::Input(
                "could not rewind the item results to the top".to_string(),
            ));
        }
    }

    Ok((image, panel, wheel_target))
}

/// Show which results have already been visited or need confirmation.
fn page_summary(
    page: &[scan::items::ItemRow],
    visited: &HashSet<(String, String)>,
    unverified: &HashSet<(String, String)>,
) -> String {
    page.iter()
        .map(|item| {
            let key = item.visit_key();
            let mark = if visited.contains(&key) {
                'x'
            } else if unverified.contains(&key) {
                '?'
            } else {
                ' '
            };
            format!("[{mark}] {}", item.name)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Visits the items in the results pane and opens their charts when available.
#[allow(clippy::print_stdout)]
async fn print_visible_items(interface: &LiveCategoryInterface<'_>) -> Result<()> {
    let args = interface.args;
    let (mut image, panel, wheel_target) = prepare_results(interface).await?;
    let unit = panel.title.bottom - panel.title.top;
    let region = panel.results;
    let mut items = Vec::new();
    let mut visited = HashSet::new();
    let mut checkpoint = checkpoint::Visits::start(&mut visited)?;
    let mut unverified = HashSet::new();
    let mut complete = false;
    let mut chart_cache = None;
    let mut price_row = None;
    let chart_output = scan::capture::output_geometry(&args.niri_tool, interface.output)
        .await
        .ok();
    for _ in 0..10_000 {
        let page =
            scan::items::recognize(&image, region, unit, &args.ocr_tool, &args.language).await?;
        let visible_names = page_summary(&page, &visited, &unverified);
        tracing::info!("New item page\n{visible_names}");
        let first_visit = items.len();
        for mut item in page {
            let key = item.visit_key();
            if visited.contains(&key) || unverified.contains(&key) {
                continue;
            }
            let confirmed = visit_item(
                interface,
                &panel,
                &mut item,
                image.dimensions(),
                &mut price_row,
                &mut chart_cache,
                chart_output.as_ref(),
            )
            .await?;
            if confirmed {
                if item.chart_visited
                    && let Some(file) = &mut checkpoint
                {
                    file.record(&key)?;
                }
                visited.insert(key);
            } else {
                unverified.insert(key);
            }
            items.push(item);
        }

        let checked_names = page_summary(&items[first_visit..], &visited, &unverified);
        if checked_names.is_empty() {
            tracing::info!("Scrolling after a page with no new visits");
        } else {
            tracing::info!("Item results before scrolling\n{checked_names}");
        }
        let png = scan::capture::capture_output(&args.capture_tool, interface.output).await?;
        let before = scan::hdv::Screenshot::decode(&png)?;
        panel.observe(&before)?;
        let (next, moved) =
            advance_item_results(interface, &panel, &wheel_target, &before, false).await?;
        image = next;
        if !moved {
            complete = true;
            break;
        }
    }
    if !complete {
        return Err(Error::Input(
            "item scan reached its page limit before the bottom".to_string(),
        ));
    }
    interface.game.check()?;
    if let Some(file) = checkpoint {
        file.finish()?;
    }
    for item in items {
        let chart = if unverified.contains(&item.visit_key()) {
            "item detail unverified"
        } else if item.chart_visited {
            "chart visited"
        } else if item.chart_button.is_some() {
            "chart skipped (did not open)"
        } else {
            "no chart detected"
        };
        println!("{} ({}) — {chart}", item.name, item.category);
    }
    Ok(())
}

/// Tries twice to move the results, comparing only the item column.
async fn advance_item_results(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    target: &scan::pointer::Target,
    before: &scan::hdv::Screenshot,
    rewind: bool,
) -> Result<(scan::hdv::Screenshot, bool)> {
    let saved = scan::items::page_pixels(before, panel.results)?;
    for attempt in 1..=2 {
        let next = scroll_item_results(interface, panel, target, rewind).await?;
        let pixels = scan::items::page_pixels(&next, panel.results)?;
        let changed = saved
            .iter()
            .zip(&pixels)
            .filter(|&(&before, &after)| (before >= 160) != (after >= 160))
            .count();
        let moved = changed > (saved.len() / 500).max(1);
        if moved || attempt == 2 {
            return Ok((next, moved));
        }
    }
    unreachable!("the second scroll attempt always returns")
}

/// Scrolls over the results and validates the fresh capture.
async fn scroll_item_results(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    target: &scan::pointer::Target,
    rewind: bool,
) -> Result<scan::hdv::Screenshot> {
    let output = interface.game.clone();
    let target = scan::pointer::Target {
        point: target.point,
        pixels: target.pixels,
    };
    let (direction, steps) = if rewind {
        (scan::pointer::Direction::Up, interface.config.rewind_steps)
    } else {
        (
            scan::pointer::Direction::Down,
            interface.config.scroll_steps,
        )
    };
    tokio::task::spawn_blocking(move || scan::pointer::scroll(&output, target, direction, steps))
        .await
        .map_err(|error| Error::Input(format!("Wayland results scroll failed: {error}")))??;
    tokio::time::sleep(Duration::from_millis(interface.config.scroll_wait_ms)).await;
    let png = scan::capture::capture_output(&interface.args.capture_tool, interface.output).await?;
    let image = scan::hdv::Screenshot::decode(&png)?;
    panel.observe(&image)?;
    Ok(image)
}

/// Opens one item and visits its chart when available.
async fn visit_item(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    item: &mut scan::items::ItemRow,
    pixels: (u32, u32),
    price_row: &mut Option<scan::items::PriceRow>,
    chart_cache: &mut Option<scan::items::CachedChart>,
    chart_output: Option<&scan::capture::OutputInfo>,
) -> Result<bool> {
    let args = interface.args;
    let row = item.bounds;
    let target = scan::pointer::Target {
        point: (
            u32::midpoint(row.left, row.right),
            u32::midpoint(row.top, row.bottom),
        ),
        pixels,
    };
    let output = interface.game.clone();
    tracing::info!("Open item: {}", item.name);
    let config = interface.config;
    tokio::task::spawn_blocking(move || {
        scan::pointer::click(&output, target, config.item_settle_ms, config.hold_ms)
    })
    .await
    .map_err(|error| Error::Input(format!("Item click failed: {error}")))??;
    tokio::time::sleep(Duration::from_millis(interface.config.refresh_ms)).await;
    let mut detail_seen = false;
    for attempt in 0..2 {
        if attempt == 1 {
            // The first capture can still show the previous item's shorter price.
            if let Some(row) = price_row {
                row.retry();
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let png = scan::capture::capture_output(&args.capture_tool, interface.output).await?;
        let current = scan::hdv::Screenshot::decode(&png)?;
        panel.observe(&current)?;
        let button =
            scan::items::chart_button(&current, panel, price_row, &args.ocr_tool, &args.language)
                .await?;
        if !matches!(button, scan::items::ChartButton::Unconfirmed) {
            detail_seen = true;
        }
        let point = match button {
            scan::items::ChartButton::Anchored(None) => return Ok(true),
            scan::items::ChartButton::Anchored(Some(point))
            | scan::items::ChartButton::Confirmed(Some(point)) => point,
            scan::items::ChartButton::Unconfirmed | scan::items::ChartButton::Confirmed(None) => {
                continue;
            }
        };
        if !press_visible_chart(interface, &current, point, chart_output).await? {
            tracing::debug!(item = %item.name, ?point, "Chart moved during hover, cancelled click");
            continue;
        }
        item.chart_button = Some(point);
        if visit_item_chart(
            interface,
            panel,
            current.dimensions(),
            chart_cache,
            chart_output,
        )
        .await?
        {
            item.chart_visited = true;
            return Ok(true);
        }
        if attempt == 0 {
            tracing::info!(item = %item.name, "Chart did not open. Rechecking the price row with OCR");
        }
    }
    tracing::warn!(item = %item.name, "Chart unavailable after fresh OCR. Continuing scan");
    Ok(detail_seen)
}

/// Check the graph after moving onto it. Overlap the capture with the second
/// half of the existing settle time and never press a stale target.
async fn press_visible_chart(
    interface: &LiveCategoryInterface<'_>,
    image: &scan::hdv::Screenshot,
    point: (u32, u32),
    chart_output: Option<&scan::capture::OutputInfo>,
) -> Result<bool> {
    let game = interface.game.clone();
    let target = scan::pointer::Target {
        point,
        pixels: image.dimensions(),
    };
    tokio::task::spawn_blocking(move || scan::pointer::position(&game, target))
        .await
        .map_err(|error| Error::Input(format!("Chart pointer movement failed: {error}")))??;

    let settle = Duration::from_millis(interface.config.chart_settle_ms);
    let deadline = tokio::time::Instant::now() + settle;
    tokio::time::sleep(settle / 2).await;
    if !scan::items::chart_stable(
        image,
        point,
        &interface.args.capture_tool,
        interface.output,
        chart_output,
    )
    .await?
    {
        return Ok(false);
    }
    tokio::time::sleep_until(deadline).await;
    let game = interface.game.clone();
    let hold = interface.config.hold_ms;
    tracing::debug!(?point, "Clicking chart after hover check");
    tokio::task::spawn_blocking(move || scan::pointer::press(&game, target, hold))
        .await
        .map_err(|error| Error::Input(format!("Chart press failed: {error}")))??;
    Ok(true)
}

/// Confirm the chart opened and return to HDV before the next item.
async fn visit_item_chart(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    pixels: (u32, u32),
    chart_cache: &mut Option<scan::items::CachedChart>,
    chart_output: Option<&scan::capture::OutputInfo>,
) -> Result<bool> {
    tokio::time::sleep(Duration::from_millis(interface.config.refresh_ms)).await;
    let args = interface.args;
    let regional_close = if let Some(saved) = chart_cache.as_ref() {
        saved
            .regional_close(&args.capture_tool)
            .await
            .unwrap_or_default()
    } else {
        None
    };
    let close_target = if let Some(close) = regional_close {
        scan::pointer::Target {
            point: close,
            pixels,
        }
    } else {
        let mut retried = false;
        let close_target = loop {
            let png = scan::capture::capture_output(&args.capture_tool, interface.output).await?;
            let chart = scan::hdv::Screenshot::decode(&png)?;
            if let Some(close) =
                scan::items::chart_close(&chart, &args.ocr_tool, &args.language, chart_cache)
                    .await?
            {
                break scan::pointer::Target {
                    point: close,
                    pixels: chart.dimensions(),
                };
            }
            if retried {
                // Only recover while the original HDV remains visible and focused.
                interface.game.check()?;
                panel.observe(&chart)?;
                return Ok(false);
            }
            retried = true;
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        if let (Some(saved), Some(output)) = (chart_cache.as_mut(), chart_output) {
            let _ = saved.remember_header(&args.capture_tool, output).await;
        }
        close_target
    };
    close_chart(interface, panel, chart_cache.as_ref(), close_target).await?;
    Ok(true)
}

/// Recheck a slow close before retrying once. Never click an unconfirmed target.
async fn close_chart(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    chart: Option<&scan::items::CachedChart>,
    close_target: scan::pointer::Target,
) -> Result<()> {
    let args = interface.args;
    click_chart_target(interface, close_target.point, close_target.pixels).await?;
    tokio::time::sleep(Duration::from_millis(interface.config.refresh_ms)).await;

    if let Some(saved) = chart
        && matches!(saved.header_disappeared(&args.capture_tool).await, Ok(true))
    {
        return Ok(());
    }
    confirm_close(
        async || {
            interface.game.check()?;
            let png = scan::capture::capture_output(&args.capture_tool, interface.output).await?;
            let image = scan::hdv::Screenshot::decode(&png)?;
            if let Some(saved) = chart
                && saved.matches(&image)?
            {
                return Ok(false);
            }
            panel.observe(&image)?;
            Ok(true)
        },
        async || click_chart_target(interface, close_target.point, close_target.pixels).await,
    )
    .await
}

/// A failed observation aborts without another click. A slow animation gets
/// one extra frame before the close target can be clicked again.
async fn confirm_close(
    mut closed: impl AsyncFnMut() -> Result<bool>,
    retry: impl AsyncFnOnce() -> Result<()>,
) -> Result<()> {
    if closed().await? {
        return Ok(());
    }
    let settle = Duration::from_millis(250);
    tokio::time::sleep(settle).await;
    if closed().await? {
        return Ok(());
    }
    tracing::warn!("Market chart still open after 250 ms, retrying confirmed close button");
    retry().await?;
    tokio::time::sleep(settle).await;
    if closed().await? {
        Ok(())
    } else {
        Err(Error::Ocr(
            "Market chart remained open after the close retry".into(),
        ))
    }
}

/// Sends one click to a confirmed chart control.
async fn click_chart_target(
    interface: &LiveCategoryInterface<'_>,
    point: (u32, u32),
    pixels: (u32, u32),
) -> Result<()> {
    let output = interface.game.clone();
    let config = interface.config;
    let target = scan::pointer::Target { point, pixels };
    tokio::task::spawn_blocking(move || {
        scan::pointer::click(&output, target, config.chart_settle_ms, config.hold_ms)
    })
    .await
    .map_err(|error| Error::Input(format!("Wayland chart click failed: {error}")))?
}

/// Captures and scrolls the HDV sidebar on one live Wayland output.
struct LiveCategoryInterface<'a> {
    /// Timing and wheel distances loaded at startup.
    config: Config,
    /// Scanner commands and OCR language.
    args: &'a Args,
    /// Niri window selected before the first capture.
    game: &'a scan::focus::Game,
    /// Wayland connector name.
    output: &'a str,
    /// Validated scroll target from the latest observation.
    target: Option<scan::pointer::Target>,
    /// Fixed title, sidebar, and track bounds for this scan.
    panel: Option<scan::hdv::CachedPanel>,
    /// Next position in the four-point checkbox click cycle.
    click_index: u8,
}

impl LiveCategoryInterface<'_> {
    /// Captures the output and updates the pointer target only after recognizing the sidebar.
    async fn capture_page(&mut self) -> Result<scan::categories::CategoryPage> {
        let png = scan::capture::capture_output(&self.args.capture_tool, self.output).await?;
        let image = scan::hdv::Screenshot::decode(&png)?;
        if self.panel.is_none() {
            self.panel = Some(self.locate_initial_panel(&image, &png).await?);
        }
        let panel = self
            .panel
            .as_ref()
            .ok_or_else(|| Error::Ocr("HDV panel has not been located".to_string()))?;
        let scrollbar = panel.observe(&image)?;
        let page = scan::categories::recognize(
            &image,
            panel.region,
            panel.title.bottom - panel.title.top,
            scrollbar,
            &self.args.ocr_tool,
            &self.args.language,
        )
        .await?;
        let region = page.region;
        let inset = ((region.right - region.left) / 10).max(1);
        self.target = Some(scan::pointer::Target {
            point: (
                region.right - inset,
                u32::midpoint(region.top, region.bottom),
            ),
            pixels: image.dimensions(),
        });
        Ok(page)
    }

    /// Locates the panel once, refining the first title box if needed.
    async fn locate_initial_panel(
        &self,
        image: &scan::hdv::Screenshot,
        png: &[u8],
    ) -> Result<scan::hdv::CachedPanel> {
        let program = &self.args.ocr_tool;
        let language = &self.args.language;
        let result = scan::ocr::recognize(program, language, png).await?;
        let title = if let Ok(title) = scan::hdv::find_title(&result.words, &result.lines) {
            title
        } else {
            let mask = image.title_mask()?;
            let result = scan::ocr::recognize(program, language, &mask).await?;
            scan::hdv::find_title(&result.words, &result.lines)?
        };

        match scan::hdv::CachedPanel::new(image, title, self.args.scan_items) {
            Ok(panel) => Ok(panel),
            Err(Error::Ocr(error)) => {
                let Some(region) = image.title_region(title) else {
                    return Err(Error::Ocr(error));
                };
                let crop = image.masked_title_crop(region)?;
                let result = scan::ocr::recognize_line(program, language, &crop).await?;
                let title =
                    scan::hdv::find_title(&result.words, &result.lines)?.to_screen_rect(region);
                scan::hdv::CachedPanel::new(image, title, self.args.scan_items)
            }
            Err(error) => Err(error),
        }
    }
}

impl scan::traversal::CategoryInterface for LiveCategoryInterface<'_> {
    async fn observe(&mut self) -> Result<scan::categories::CategoryPage> {
        self.target = None;
        match self.capture_page().await {
            Err(Error::Ocr(_)) => {
                tokio::time::sleep(Duration::from_millis(250)).await;
                self.capture_page().await
            }
            result => result,
        }
    }

    async fn scroll(&mut self, direction: scan::pointer::Direction) -> Result<()> {
        let target = self.target.take().ok_or_else(|| {
            Error::Input("live scrolling requires a fresh HDV observation".to_string())
        })?;
        let title = self
            .panel
            .as_ref()
            .map(|panel| panel.title)
            .ok_or_else(|| {
                Error::Input("live scrolling requires a confirmed HDV title".to_string())
            })?;
        let title_target = scan::pointer::Target {
            point: (
                u32::midpoint(title.left, title.right),
                u32::midpoint(title.top, title.bottom),
            ),
            pixels: target.pixels,
        };
        let output = self.game.clone();
        let config = self.config;
        tokio::task::spawn_blocking(move || {
            scan::pointer::click(&output, title_target, 250, config.hold_ms)?;
            std::thread::sleep(Duration::from_millis(250));
            scan::pointer::scroll(&output, target, direction, config.category_steps)
        })
        .await
        .map_err(|error| Error::Input(format!("Wayland scroll task failed: {error}")))??;
        tokio::time::sleep(Duration::from_millis(self.config.scroll_wait_ms)).await;
        Ok(())
    }

    async fn click(&mut self, checkbox: scan::hdv::Rect) -> Result<()> {
        let frame = self.target.ok_or_else(|| {
            Error::Input("checkbox selection requires a fresh HDV observation".to_string())
        })?;
        let x = u32::midpoint(checkbox.left, checkbox.right);
        let y = u32::midpoint(checkbox.top, checkbox.bottom);
        let dx = (checkbox.right - checkbox.left) / 8;
        let dy = (checkbox.bottom - checkbox.top) / 8;
        let point = match self.click_index {
            0 => (x - dx, y - dy),
            1 => (x + dx, y - dy),
            2 => (x + dx, y + dy),
            _ => (x - dx, y + dy),
        };
        self.click_index = (self.click_index + 1) % 4;
        let target = scan::pointer::Target {
            point,
            pixels: frame.pixels,
        };
        let output = self.game.clone();
        let config = self.config;
        tokio::task::spawn_blocking(move || {
            scan::pointer::click(&output, target, config.item_settle_ms, config.hold_ms)
        })
        .await
        .map_err(|error| Error::Input(format!("Wayland click task failed: {error}")))??;
        tokio::time::sleep(Duration::from_millis(250)).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn only_retry_a_chart_that_is_still_confirmed() {
        for (closed_after, retries, success) in
            [(1, 0, true), (2, 0, true), (3, 1, true), (4, 1, false)]
        {
            let mut observed = 0;
            let mut clicks = 0;
            let result = confirm_close(
                async || {
                    observed += 1;
                    Ok(observed == closed_after)
                },
                async || {
                    clicks += 1;
                    Ok(())
                },
            )
            .await;
            assert_eq!((clicks, result.is_ok()), (retries, success));
        }
        let mut clicked = false;
        let result = confirm_close(
            async || Err(Error::Input("focus lost".into())),
            async || {
                clicked = true;
                Ok(())
            },
        )
        .await;
        assert!(result.is_err() && !clicked);
    }
}
