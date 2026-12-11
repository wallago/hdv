//! Main application.

use std::time::Duration;

use crate::{args::Args, prelude::*, scan};

/// Runs Niri discovery or scans the live HDV categories on a named output.
#[allow(clippy::print_stdout)]
pub(crate) async fn run(args: &Args) -> Result<()> {
    if args.list_outputs {
        return scan::capture::list_outputs(&args.niri_tool).await;
    }
    if args.list_windows {
        return scan::capture::list_windows(&args.niri_tool).await;
    }

    let output = args.output.as_deref().ok_or_else(|| {
        Error::Input("choose --output <NAME>, --list-outputs, or --list-windows".to_string())
    })?;
    let mut interface = LiveCategoryInterface {
        args,
        output,
        target: None,
        panel: None,
        click_index: 0,
    };
    let report = scan::traversal::scan(&mut interface).await?;

    if args.json {
        let output = serde_json::to_string_pretty(&report)
            .map_err(|error| Error::Ocr(format!("could not encode JSON: {error}")))?;
        println!("{output}");
    } else {
        for category in report.categories {
            println!("{}", category.name);
        }
        let stop = serde_json::to_value(report.stop)
            .map_err(|error| Error::Ocr(format!("could not encode stop reason: {error}")))?;
        println!("Category scan ended ({})", stop.as_str().unwrap_or_default());
    }
    Ok(())
}

/// Captures and scrolls the HDV sidebar on one live Wayland output.
struct LiveCategoryInterface<'a> {
    /// Scanner commands and OCR language.
    args: &'a Args,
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
        let panel = self.panel.as_ref().ok_or_else(|| {
            Error::Ocr("HDV panel has not been located".to_string())
        })?;
        let scrollbar = panel.observe(&image)?;
        let page = scan::categories::recognize(
            &image,
            panel.region,
            panel.title.bottom - panel.title.top,
            scrollbar,
            &self.args.ocr_tool,
            &self.args.language,
        ).await?;
        let region = page.region;
        let inset = ((region.right - region.left) / 10).max(1);
        self.target = Some(scan::pointer::Target {
            point: (region.right - inset, u32::midpoint(region.top, region.bottom)),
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

        match scan::hdv::CachedPanel::new(image, title) {
            Ok(panel) => Ok(panel),
            Err(Error::Ocr(error)) => {
                let Some(region) = image.title_region(title) else {
                    return Err(Error::Ocr(error));
                };
                tracing::debug!(%error, "Refining the initial HDV title bounds");
                let crop = image.masked_title_crop(region)?;
                let result = scan::ocr::recognize_line(program, language, &crop).await?;
                let title = scan::hdv::find_title(&result.words, &result.lines)?
                    .from_ocr_crop(region);
                scan::hdv::CachedPanel::new(image, title)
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
        let title = self.panel.as_ref().map(|panel| panel.title).ok_or_else(|| {
            Error::Input("live scrolling requires a confirmed HDV title".to_string())
        })?;
        let title_target = scan::pointer::Target {
            point: (
                u32::midpoint(title.left, title.right),
                u32::midpoint(title.top, title.bottom),
            ),
            pixels: target.pixels,
        };
        let output = self.output.to_string();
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
        let output = self.output.to_string();
        tokio::task::spawn_blocking(move || scan::pointer::click(&output, target, 0))
            .await
            .map_err(|error| Error::Input(format!("Wayland click task failed: {error}")))??;
        tokio::time::sleep(Duration::from_millis(250)).await;
        Ok(())
    }
}
