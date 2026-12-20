//! Main application.

use std::{collections::HashSet, time::Duration};

use crate::{args::Args, prelude::*, scan};

/// Runs Niri discovery or scans the live HDV categories on a named output.
pub(crate) async fn run(args: &Args) -> Result<()> {
    if args.list_outputs {
        return scan::capture::list_outputs(&args.niri_tool).await;
    }
    if args.list_windows {
        return scan::capture::list_windows(&args.niri_tool).await;
    }

    let output = args.output.as_deref().ok_or_else(|| {
        Error::Input(
            "use --output <NAME> with --scan-item or --check-categories, or use --list-outputs or --list-windows".to_string()
        )
    })?;
    tracing::info!(binary = ?std::env::current_exe().ok(), "Starting live scan");
    if args.manual_focus {
        return scan_live(args, output).await;
    }
    let terminal = scan::focus::session_terminal(&args.niri_tool, output).await;
    let result = scan_live(args, output).await;
    if let Err(error) = scan::focus::restore(&args.niri_tool, output, terminal).await {
        tracing::warn!(%error, "Could not return to the HDV terminal");
    }
    result
}

/// Run the scan after the selected game gains focus.
#[allow(clippy::print_stdout)]
async fn scan_live(args: &Args, output: &str) -> Result<()> {
    let game =
        scan::focus::activate(&args.niri_tool, output, args.window_id, args.manual_focus).await?;
    let mut interface = LiveCategoryInterface {
        args,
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

/// Locate the results, activate the panel and optionally rewind it.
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
    if !args.probe_item {
        let title = panel.title;
        let title_target = scan::pointer::Target {
            point: (
                u32::midpoint(title.left, title.right),
                u32::midpoint(title.top, title.bottom),
            ),
            pixels: image.dimensions(),
        };
        let output = interface.game.clone();
        tracing::debug!("Clicking the HDV title before opening the first item");
        tokio::task::spawn_blocking(move || scan::pointer::click(&output, title_target, 250))
            .await
            .map_err(|error| Error::Input(format!("Wayland HDV title click failed: {error}")))??;
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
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

/// Re-read the list between left-clicks so an expanded detail cannot become a target.
async fn probe_items(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    image: &scan::hdv::Screenshot,
) -> Result<()> {
    let args = interface.args;
    let unit = panel.title.bottom - panel.title.top;
    let mut page =
        scan::items::recognize(image, panel.results, unit, &args.ocr_tool, &args.language).await?;
    tracing::debug!(?page, "Probe rows before first click");
    let (first, rest) = page
        .split_first_mut()
        .ok_or_else(|| Error::Ocr("No item to probe".into()))?;
    let index = scan::items::next_probe_row(first, rest)
        .ok_or_else(|| Error::Ocr("Probe needs two distinct visible items".into()))?;
    tracing::info!(preferred = %rest[index].name, "Planned second probe item");
    let mut cache = None;
    let one = visit_item(
        interface,
        panel,
        first,
        image.dimensions(),
        &mut cache,
        None,
    )
    .await?;
    tracing::info!(item = %first.name, price_label_visible = one, "Probe 1/2");

    let png = scan::capture::capture_output(&args.capture_tool, interface.output).await?;
    let current = scan::hdv::Screenshot::decode(&png)?;
    panel.observe(&current)?;
    let mut rows = scan::items::recognize(
        &current,
        panel.results,
        unit,
        &args.ocr_tool,
        &args.language,
    )
    .await?;
    tracing::debug!(?rows, "Probe rows after first click");
    let selected = scan::items::resolve_probe_row(first, rest, &rows).ok_or_else(|| {
        Error::Ocr("No distinct item below the first row matched both captures. See -vv for both row lists".into())
    })?;
    let second = &mut rows[selected];
    tracing::info!(item = %second.name, bounds = ?second.bounds, "Selected second probe item");
    let two = visit_item(
        interface,
        panel,
        second,
        current.dimensions(),
        &mut cache,
        None,
    )
    .await?;
    tracing::info!(item = %second.name, price_label_visible = two, "Probe 2/2");
    let count = u8::from(one) + u8::from(two);
    tracing::info!("Probe complete. Left price label visible after {count}/2 clicks");
    if count < 2 {
        return Err(Error::Ocr(format!(
            "Left price label missing after {} of 2 clicks",
            2 - count
        )));
    }
    Ok(())
}

/// Visits the items in the results pane and opens their charts when available.
#[allow(clippy::print_stdout)]
async fn print_visible_items(interface: &LiveCategoryInterface<'_>) -> Result<()> {
    let args = interface.args;
    let (mut image, panel, wheel_target) = prepare_results(interface).await?;
    let unit = panel.title.bottom - panel.title.top;
    let region = panel.results;
    if args.probe_item {
        return probe_items(interface, &panel, &image).await;
    }
    let mut items = Vec::new();
    let mut visited = HashSet::new();
    let mut unverified = HashSet::new();
    let mut complete = false;
    let mut chart_cache = None;
    let chart_output = match scan::capture::output_geometry(&args.niri_tool, interface.output).await
    {
        Ok(output) => Some(output),
        Err(error) => {
            tracing::debug!(%error, "Using full-output chart captures");
            None
        }
    };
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
                &mut chart_cache,
                chart_output.as_ref(),
            )
            .await?;
            tracing::debug!(
                item = %item.name,
                category = %item.category,
                visit_key = ?key,
                chart_visited = item.chart_visited,
                "Finished item visit"
            );
            if confirmed {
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
    for item in items {
        let chart = if unverified.contains(&item.visit_key()) {
            "item detail unverified"
        } else if item.chart_visited {
            "chart visited"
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
    let direction = if rewind { "up" } else { "down" };
    for attempt in 1..=2 {
        let next = scroll_item_results(interface, panel, target, rewind).await?;
        let pixels = scan::items::page_pixels(&next, panel.results)?;
        let changed = saved
            .iter()
            .zip(&pixels)
            .filter(|&(&before, &after)| (before >= 160) != (after >= 160))
            .count();
        let moved = changed > (saved.len() / 500).max(1);
        tracing::debug!(direction, attempt, changed, moved, "Checked item scroll");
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
    tokio::task::spawn_blocking(move || {
        if rewind {
            scan::pointer::scroll(&output, target, scan::pointer::Direction::Up)
        } else {
            scan::pointer::scroll_results(&output, target)
        }
    })
    .await
    .map_err(|error| Error::Input(format!("Wayland results scroll failed: {error}")))??;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let png = scan::capture::capture_output(&interface.args.capture_tool, interface.output).await?;
    let image = scan::hdv::Screenshot::decode(&png)?;
    panel.observe(&image)?;
    Ok(image)
}

/// Check that the row still contains the intended item after the hover delay.
async fn check_probe_target(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    item: &scan::items::ItemRow,
    target: scan::pointer::Target,
) -> Result<scan::hdv::Screenshot> {
    let args = interface.args;
    let png = scan::capture::capture_output(&args.capture_tool, interface.output).await?;
    let image = scan::hdv::Screenshot::decode(&png)?;
    panel.observe(&image)?;
    let rows = scan::items::recognize(
        &image,
        panel.results,
        panel.title.bottom - panel.title.top,
        &args.ocr_tool,
        &args.language,
    )
    .await?;
    let actual = rows
        .iter()
        .find(|row| (row.bounds.top..row.bounds.bottom).contains(&target.point.1));
    tracing::info!(expected = %item.name, observed = ?actual.map(|row| &row.name), "Probe row immediately before click");
    if actual.is_none_or(|row| row.visit_key().0 != item.visit_key().0) {
        return Err(Error::Input(
            "Probe row changed or became unreadable during hover. Click cancelled".into(),
        ));
    }
    Ok(image)
}

/// Report visual changes in the left crop without treating animations as confirmation.
fn log_probe_change(
    before: &scan::hdv::Screenshot,
    after: &scan::hdv::Screenshot,
    panel: &scan::hdv::CachedPanel,
) -> Result<()> {
    let area = scan::items::detail_region(after, panel.region, panel.results, panel.title)?;
    let mut changed = 0_u64;
    let mut total = 0_u64;
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let old = scan::hdv::luminance(before.pixel(x, y));
            let new = scan::hdv::luminance(after.pixel(x, y));
            changed += u64::from(old.abs_diff(new) >= 24);
            total += 1;
        }
    }
    tracing::info!(
        ?area,
        changed,
        total,
        "Left panel pixel changes after click"
    );
    Ok(())
}

/// Opens one item and visits its chart when available.
async fn visit_item(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    item: &mut scan::items::ItemRow,
    pixels: (u32, u32),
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
    tracing::debug!(point = ?target.point, "Item click target");
    let click_point = target.point;
    let probe = args.probe_item;
    let input = if args.x11_click {
        scan::pointer::ItemInput::XClick
    } else if args.x11_move {
        scan::pointer::ItemInput::XMove
    } else {
        scan::pointer::ItemInput::Wayland
    };
    let logical = if args.x11_move {
        scan::capture::output_geometry(&args.niri_tool, interface.output)
            .await?
            .logical_size()
    } else {
        pixels
    };
    tokio::task::spawn_blocking(move || {
        scan::pointer::hover_item(&output, target, input, probe, logical)
    })
    .await
    .map_err(|error| Error::Input(format!("Item hover failed: {error}")))??;
    let before = if probe {
        Some(check_probe_target(interface, panel, item, target).await?)
    } else {
        None
    };
    let output = interface.game.clone();
    tokio::task::spawn_blocking(move || scan::pointer::click_item(&output, target, input, probe))
        .await
        .map_err(|error| Error::Input(format!("Item click failed: {error}")))??;
    tokio::time::sleep(Duration::from_millis(if probe { 2000 } else { 100 })).await;
    let mut retried = false;
    let chart_pixels = loop {
        let png = scan::capture::capture_output(&args.capture_tool, interface.output).await?;
        let current = scan::hdv::Screenshot::decode(&png)?;
        panel.observe(&current)?;
        if let Some(previous) = &before {
            log_probe_change(previous, &current, panel)?;
        }
        match scan::items::chart_button(
            &current,
            panel.region,
            panel.results,
            panel.title,
            &args.ocr_tool,
            &args.language,
        )
        .await
        {
            Ok(scan::items::ChartButton::Confirmed(button)) => {
                item.chart_button = button;
                break current.dimensions();
            }
            Ok(scan::items::ChartButton::Unconfirmed { crop, text }) => {
                if retried {
                    log_unverified_item(&item.name, click_point, &crop, &text);
                    return Ok(false);
                }
                retried = true;
                tracing::debug!(item = %item.name, "Retrying item detail capture");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Err(error) => return Err(error),
        }
    };
    if probe {
        return Ok(true);
    }
    if let Some(point) = item.chart_button {
        visit_item_chart(
            interface,
            panel,
            point,
            chart_pixels,
            chart_cache,
            chart_output,
            &item.name,
        )
        .await?;
        item.chart_visited = true;
    }
    Ok(true)
}

/// Saves the exact failed OCR crop and reports the unverified item.
fn log_unverified_item(item: &str, point: (u32, u32), crop: &[u8], text: &str) {
    use std::{fs::OpenOptions, io::Write as _, os::unix::fs::OpenOptionsExt as _};

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "hdv-scan-detail-{}-{timestamp}.pgm",
        std::process::id()
    ));
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut file| file.write_all(crop))
    {
        Ok(()) => {
            tracing::warn!(item, ?point, crop = %path.display(), ocr = ?text, "Item detail unverified");
        }
        Err(error) => {
            tracing::warn!(item, ?point, ocr = ?text, %error, "Item detail unverified and crop could not be saved");
        }
    }
}

/// Visits one chart and confirms HDV is visible again before the next item.
async fn visit_item_chart(
    interface: &LiveCategoryInterface<'_>,
    panel: &scan::hdv::CachedPanel,
    point: (u32, u32),
    pixels: (u32, u32),
    chart_cache: &mut Option<scan::items::CachedChart>,
    chart_output: Option<&scan::capture::OutputInfo>,
    item_name: &str,
) -> Result<()> {
    click_chart_target(interface.game, point, pixels).await?;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let args = interface.args;
    let regional_close = if let Some(saved) = chart_cache.as_ref() {
        match saved.regional_close(&args.capture_tool).await {
            Ok(close) => close,
            Err(error) => {
                tracing::debug!(%error, "Chart header capture failed");
                None
            }
        }
    } else {
        None
    };
    let close_target = if let Some(close) = regional_close {
        tracing::debug!("Confirmed the chart from its header crop");
        scan::pointer::Target {
            point: close,
            pixels,
        }
    } else {
        let mut retried = false;
        let close_target = loop {
            let png = scan::capture::capture_output(&args.capture_tool, interface.output).await?;
            let chart = scan::hdv::Screenshot::decode(&png)?;
            match scan::items::chart_close(&chart, &args.ocr_tool, &args.language, chart_cache)
                .await
            {
                Ok(close) => {
                    break scan::pointer::Target {
                        point: close,
                        pixels: chart.dimensions(),
                    };
                }
                Err(Error::Ocr(message))
                    if message == "could not confirm the Cours du marché window" =>
                {
                    if retried {
                        return Err(Error::Ocr(format!(
                            "{message} for '{item_name}' after clicking {point:?}"
                        )));
                    }
                    retried = true;
                    tracing::debug!(item = %item_name, ?point, "Retrying chart open confirmation");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                Err(error) => return Err(error),
            }
        };
        if let (Some(saved), Some(output)) = (chart_cache.as_mut(), chart_output)
            && let Err(error) = saved.remember_header(&args.capture_tool, output).await
        {
            tracing::debug!(%error, "Could not cache the chart header crop");
        }
        close_target
    };
    click_chart_target(interface.game, close_target.point, close_target.pixels).await?;
    tokio::time::sleep(Duration::from_millis(100)).await;

    if let Some(saved) = chart_cache.as_ref() {
        match saved.header_disappeared(&args.capture_tool).await {
            Ok(true) => {
                tracing::debug!("Confirmed chart closure from its header crop");
                return Ok(());
            }
            Ok(false) => {}
            Err(error) => tracing::debug!(%error, "Chart closure crop capture failed"),
        }
    }
    let png = scan::capture::capture_output(&args.capture_tool, interface.output).await?;
    let live_hdv = scan::hdv::Screenshot::decode(&png)?;
    if let Some(saved) = chart_cache.as_ref()
        && saved.matches(&live_hdv)?
    {
        return Err(Error::Ocr(
            "the market chart remained open after clicking its close button".to_string(),
        ));
    }
    panel.observe(&live_hdv)?;
    Ok(())
}

/// Sends one click to a confirmed chart control.
async fn click_chart_target(
    output: &scan::focus::Game,
    point: (u32, u32),
    pixels: (u32, u32),
) -> Result<()> {
    let output = output.clone();
    let target = scan::pointer::Target { point, pixels };
    tokio::task::spawn_blocking(move || scan::pointer::click(&output, target, 0))
        .await
        .map_err(|error| Error::Input(format!("Wayland chart click failed: {error}")))?
}

/// Captures and scrolls the HDV sidebar on one live Wayland output.
struct LiveCategoryInterface<'a> {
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
        let title = match scan::hdv::find_title(&result.words, &result.lines) {
            Ok(title) => title,
            Err(error) => {
                tracing::debug!(%error, "Retrying full-frame title recognition with a bright-text mask");
                let mask = image.title_mask()?;
                let result = scan::ocr::recognize(program, language, &mask).await?;
                scan::hdv::find_title(&result.words, &result.lines)?
            }
        };

        match scan::hdv::CachedPanel::new(image, title, self.args.scan_items) {
            Ok(panel) => Ok(panel),
            Err(Error::Ocr(error)) => {
                let Some(region) = image.title_region(title) else {
                    return Err(Error::Ocr(error));
                };
                tracing::debug!(%error, "Refining the initial HDV title bounds");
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
            Err(Error::Ocr(error)) => {
                tracing::debug!(%error, "HDV recognition failed; taking one fresh capture");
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
        tokio::task::spawn_blocking(move || {
            tracing::debug!("Clicking the HDV title before scrolling");
            scan::pointer::click(&output, title_target, 250)?;
            std::thread::sleep(Duration::from_millis(250));
            scan::pointer::scroll(&output, target, direction)
        })
        .await
        .map_err(|error| Error::Input(format!("Wayland scroll task failed: {error}")))??;
        tokio::time::sleep(Duration::from_millis(300)).await;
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
        tokio::task::spawn_blocking(move || scan::pointer::click(&output, target, 0))
            .await
            .map_err(|error| Error::Input(format!("Wayland click task failed: {error}")))??;
        tokio::time::sleep(Duration::from_millis(250)).await;
        Ok(())
    }
}
