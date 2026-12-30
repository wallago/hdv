//! Main application.

mod checkpoint;
mod hints;
mod journal;

use std::{collections::HashSet, time::Duration};

use self::journal::{Journal, Outcome};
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
    tracing::debug!(?config, "Scanner timing and scrolling");
    let live = hints::Live::start();
    let engine = scan::ocr::Engine::new(&args.ocr_tool, &args.language);
    engine.warm();
    let game = scan::focus::wait_for_game(&args.niri_tool, output, args.window_id).await?;
    let mut interface = LiveCategoryInterface {
        args,
        engine: &engine,
        config,
        output: &game.output,
        game: &game,
        target: None,
        panel: None,
        click_index: 0,
    };
    if args.scan_items {
        let mut state = ScanState {
            live,
            journal: Journal::start(),
            ..ScanState::default()
        };
        let started = std::time::Instant::now();
        let result = print_visible_items(&interface, &mut state).await;
        state.report(true);
        let totals = format!("{} items · {} charts opened", state.completed, state.charts);
        state.journal.finish(&totals);
        tracing::info!(
            elapsed_s = started.elapsed().as_secs(),
            items = state.completed,
            charts = state.charts,
            "Scan summary"
        );
        return result;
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

/// Visits the items in the results pane and opens their charts when available.
#[allow(clippy::print_stdout)]
async fn print_visible_items(
    interface: &LiveCategoryInterface<'_>,
    state: &mut ScanState,
) -> Result<()> {
    let args = interface.args;
    let (mut image, panel, wheel_target) = prepare_results(interface).await?;
    let unit = panel.title.bottom - panel.title.top;
    let region = panel.results;
    let mut items = Vec::new();
    let mut visited = HashSet::new();
    let mut checkpoint = checkpoint::Visits::start(&mut visited)?;
    let mut unverified = HashSet::new();
    let mut complete = false;
    let panel_active = std::env::var_os("HDV_PANEL").is_some();
    let chart_output = scan::capture::output_geometry(&args.niri_tool, interface.output)
        .await
        .ok();
    for _ in 0..10_000 {
        let page = scan::items::recognize(&image, region, unit, interface.engine, &mut state.known)
            .await?;
        state.journal.page(page.len(), state.known.overlaps);
        let visible = page.len();
        for (index, mut item) in page.into_iter().enumerate() {
            let key = item.visit_key();
            let known_name = visited.contains(&key) || unverified.contains(&key);
            if state.journal.handled(&item, &key, known_name) {
                state.journal.row(&item, &key, Outcome::Seen);
                continue;
            }
            if panel_active {
                let name: String = item.name.chars().filter(|ch| !ch.is_control()).collect();
                eprintln!("@hdv item {name}");
                eprintln!("@hdv row {} {visible}", index + 1);
            }
            let confirmed = visit_item(
                interface,
                &panel,
                &mut item,
                image.dimensions(),
                state,
                chart_output.as_ref(),
            )
            .await?;
            let outcome = match (confirmed, item.chart_visited) {
                (_, true) => Outcome::Opened,
                (true, false) => Outcome::NoChart,
                (false, false) => Outcome::Unconfirmed,
            };
            state.journal.row(&item, &key, outcome);
            if confirmed {
                if item.chart_visited
                    && item.reading != scan::items::Reading::Unreadable
                    && let Some(file) = &mut checkpoint
                {
                    file.record(&key)?;
                }
                visited.insert(key);
            } else {
                unverified.insert(key);
            }
            state.advance(item.chart_visited, panel_active);
            items.push(item);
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
    if std::env::var_os("HDV_SESSION").is_some() {
        return Ok(());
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

/// Captures to compare after one scroll before deciding that nothing moved.
const SCROLL_CHECKS: usize = 8;
/// Fewer captures when no movement is expected: at the top or bottom.
const EDGE_CHECKS: usize = 2;

/// Moves the results, comparing only the item column. The game can take over a
/// second to draw a scroll, so wait for it before sending another: both would
/// apply and skip rows. The list has ended when two scrolls change nothing.
async fn advance_item_results(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    target: &scan::pointer::Target,
    before: &scan::hdv::Screenshot,
    rewind: bool,
) -> Result<(scan::hdv::Screenshot, bool)> {
    let saved = scan::items::page_pixels(before, panel.results)?;
    let below = |image: &_| scan::items::more_below(image, panel.results);
    let checks = if rewind || below(before) == Some(false) {
        EDGE_CHECKS
    } else {
        SCROLL_CHECKS
    };
    let mut attempt = 1;
    loop {
        let mut next = scroll_item_results(interface, panel, target, rewind).await?;
        for check in 0..checks {
            if check > 0 {
                next = capture_results(interface, panel).await?;
            }
            if page_moved(&saved, &scan::items::page_pixels(&next, panel.results)?) {
                if check > 0 {
                    tracing::debug!(check, "The list moved late");
                    // The first changed frame can still be moving.
                    next = capture_results(interface, panel).await?;
                }
                return Ok((next, true));
            }
        }
        let unfinished = !rewind && below(&next) == Some(true);
        if attempt >= 2 && !unfinished {
            return Ok((next, false));
        }
        if attempt >= 4 {
            return Err(Error::Input(
                "the list stopped scrolling before its end".to_string(),
            ));
        }
        attempt += 1;
    }
}

/// Whether enough text pixels changed for the page to have scrolled.
fn page_moved(before: &[u8], after: &[u8]) -> bool {
    let changed = before
        .iter()
        .zip(after)
        .filter(|&(&before, &after)| (before >= 160) != (after >= 160))
        .count();
    changed > (before.len() / 500).max(1)
}

/// Waits for the game to draw, then captures the results.
async fn capture_results(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
) -> Result<scan::hdv::Screenshot> {
    tokio::time::sleep(Duration::from_millis(interface.config.scroll_wait_ms)).await;
    let png = scan::capture::capture_output(&interface.args.capture_tool, interface.output).await?;
    let image = scan::hdv::Screenshot::decode(&png)?;
    panel.observe(&image)?;
    Ok(image)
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
    capture_results(interface, panel).await
}

/// Visual calibration and optional sniffer feedback for a single scan.
#[derive(Default)]
struct ScanState {
    /// Completed visits, including missing charts.
    completed: usize,
    /// Charts opened and closed successfully.
    charts: usize,
    /// Outcome of every row, for the log and the panel.
    journal: Journal,
    /// Cards already read, to skip them after a scroll.
    known: scan::items::KnownCards,
    /// Stable price label and chart template.
    price_row: Option<scan::items::PriceRow>,
    /// Last confirmed chart header.
    chart_cache: Option<scan::items::CachedChart>,
    /// Time-bounded session hints and measured price widths.
    live: hints::Live,
}

impl ScanState {
    /// Update the panel after each item and keep plain logs sparse.
    fn advance(&mut self, opened: bool, panel_active: bool) {
        self.completed += 1;
        self.charts += usize::from(opened);
        if panel_active {
            self.report(false);
        } else if self.completed.is_multiple_of(10) {
            tracing::info!(
                "Scanned {} items, opened {} charts",
                self.completed,
                self.charts
            );
        }
    }

    /// Report from the outer scan scope so errors also retain the final counters.
    fn report(&self, finished: bool) {
        let (calls, ms) = scan::ocr::totals();
        let reused = self.known.reused;
        self.live.report(finished);
        if std::env::var_os("HDV_PANEL").is_some() {
            eprintln!(
                "@hdv scan {} items · {} charts opened",
                self.completed, self.charts
            );
            eprintln!("@hdv rows {}", self.journal.summary());
            eprintln!("@hdv ocr {calls} calls · {ms} ms · {reused} rows reused");
        } else if finished {
            tracing::info!("Rows: {}", self.journal.summary());
            tracing::info!("OCR {calls} calls in {ms} ms, {reused} rows reused after scrolling");
        }
    }
}

/// Opens one item and visits its chart when available.
async fn visit_item(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    item: &mut scan::items::ItemRow,
    pixels: (u32, u32),
    state: &mut ScanState,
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
    tracing::debug!("Open item: {}", item.name);
    let config = interface.config;
    let since = tokio::task::spawn_blocking(move || {
        scan::pointer::timed_click(&output, target, config.item_settle_ms, config.hold_ms)
    })
    .await
    .map_err(|error| Error::Input(format!("Item click failed: {error}")))??;
    state.live.select(since, config.refresh_ms).await;
    state.live.trace_selection(&item.name, since);
    let predicted = state.live.predict();
    if let Some(point) = predicted {
        state.live.stats.predicted += 1;
        if open_chart(interface, panel, item, point, pixels, state, chart_output).await? {
            return Ok(true);
        }
        state.live.stats.misses += 1;
        state.live.invalidate();
        state.price_row = None;
        tracing::debug!(item=%item.name, ?point,"HDV chart prediction missed");
    }
    let mut detail_seen = false;
    for attempt in 0..2 {
        if attempt == 1 {
            // The first capture can still show the previous item's shorter price.
            if let Some(row) = &mut state.price_row {
                row.retry();
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        state.live.stats.captures += 1;
        let png = scan::capture::capture_output(&args.capture_tool, interface.output).await?;
        let current = scan::hdv::Screenshot::decode(&png)?;
        panel.observe(&current)?;
        let button =
            scan::items::chart_button(&current, panel, &mut state.price_row, interface.engine)
                .await?;
        tracing::debug!(item=%item.name, attempt=attempt+1, ?button, "HDV chart visual check");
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
        let widths = state
            .price_row
            .as_ref()
            .and_then(|row| row.text_widths(&current, panel));
        if attempt == 0 && !state.live.agrees(widths) {
            tracing::debug!(?widths, "HDV chart price width mismatch, retrying");
            continue;
        }
        if open_chart(
            interface,
            panel,
            item,
            point,
            current.dimensions(),
            state,
            chart_output,
        )
        .await?
        {
            if let Some(previous) = predicted {
                let (dx, dy) = correction(previous, point);
                tracing::debug!(item=%item.name, predicted=?previous, recovered=?point, dx, dy, "HDV chart recovered");
            }
            state.live.learn(point, widths);
            return Ok(true);
        }
        if attempt == 0 {
            tracing::debug!(item = %item.name, "Chart did not open. Rechecking the price row with OCR");
        }
    }
    tracing::warn!(item = %item.name, "Chart unavailable after fresh OCR. Continuing scan");
    Ok(detail_seen)
}

/// Signed change from the prediction to the successful visual click.
fn correction(predicted: (u32, u32), recovered: (u32, u32)) -> (i64, i64) {
    (
        i64::from(recovered.0) - i64::from(predicted.0),
        i64::from(recovered.1) - i64::from(predicted.1),
    )
}

/// A history response can shorten the wait but the chart must still be visible.
async fn open_chart(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    item: &mut scan::items::ItemRow,
    point: (u32, u32),
    pixels: (u32, u32),
    state: &mut ScanState,
    chart_output: Option<&scan::capture::OutputInfo>,
) -> Result<bool> {
    let since = click_chart_target(interface, point, pixels).await?;
    tracing::debug!(item=%item.name, ?point, ?pixels, predicted=state.live.predict().is_some(),
        response_to_press_ms=?state.live.response_age(since),
        xwayland_verified=interface.game.x_display.is_some(), "HDV chart press");
    item.chart_button = Some(point);
    let history_matched = state.live.history(since, interface.config.refresh_ms).await;
    item.chart_visited = visit_item_chart(
        interface,
        panel,
        pixels,
        &mut state.chart_cache,
        chart_output,
    )
    .await?;
    tracing::debug!(item=%item.name, ?point, opened=item.chart_visited,
        history_matched, "HDV chart result");
    Ok(item.chart_visited)
}

/// Confirm the chart opened and return to HDV before the next item.
async fn visit_item_chart(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    pixels: (u32, u32),
    chart_cache: &mut Option<scan::items::CachedChart>,
    chart_output: Option<&scan::capture::OutputInfo>,
) -> Result<bool> {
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
                scan::items::chart_close(&chart, interface.engine, chart_cache).await?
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
        async || {
            click_chart_target(interface, close_target.point, close_target.pixels)
                .await
                .map(drop)
        },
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
) -> Result<u128> {
    let output = interface.game.clone();
    let config = interface.config;
    let target = scan::pointer::Target { point, pixels };
    tokio::task::spawn_blocking(move || {
        scan::pointer::timed_click(&output, target, config.chart_settle_ms, config.hold_ms)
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
    /// Tesseract, already loading when the scan starts.
    engine: &'a scan::ocr::Engine,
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
            self.engine,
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

    /// Locates the panel once. Only the bright text is read first: on the whole
    /// screenshot, the scene behind the panel can hide the title or give it a
    /// box only a few pixels high.
    async fn locate_initial_panel(
        &self,
        image: &scan::hdv::Screenshot,
        png: &[u8],
    ) -> Result<scan::hdv::CachedPanel> {
        let mask = image.title_mask()?;
        match self.panel_from(image, &mask).await {
            Err(Error::Ocr(error)) => {
                tracing::debug!(%error, "Reading the whole screenshot for the HDV title");
                self.panel_from(image, png).await
            }
            result => result,
        }
    }

    /// Finds the title in one version of the screenshot, refining its box if needed.
    async fn panel_from(
        &self,
        image: &scan::hdv::Screenshot,
        encoded: &[u8],
    ) -> Result<scan::hdv::CachedPanel> {
        let result = self.engine.recognize(encoded).await?;
        let title = scan::hdv::find_title(&result.words, &result.lines)?;
        match scan::hdv::CachedPanel::new(image, title, self.args.scan_items) {
            Ok(panel) => Ok(panel),
            Err(Error::Ocr(error)) => {
                let Some(region) = image.title_region(title) else {
                    return Err(Error::Ocr(error));
                };
                let crop = image.masked_title_crop(region)?;
                let result = self.engine.recognize_line(&crop).await?;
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
    #[test]
    fn correction_points_from_prediction_to_successful_retry() {
        assert_eq!(correction((450, 640), (420, 642)), (-30, 2));
        assert_eq!(correction((455, 640), (490, 637)), (35, -3));
    }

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
