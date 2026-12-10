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
        last_title: None,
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
    /// Title bounds from the last frame in which the sidebar was recognized.
    last_title: Option<scan::hdv::TitleAnchor>,
    /// Next position in the four-point checkbox click cycle.
    click_index: u8,
}

impl LiveCategoryInterface<'_> {
    /// Captures the output and updates the pointer target only after recognizing the sidebar.
    async fn capture_page(&mut self) -> Result<scan::categories::CategoryPage> {
        let png = scan::capture::capture_output(&self.args.capture_tool, self.output).await?;
        let image = scan::hdv::Screenshot::decode(&png)?;
        let (title, page) = self.recognize_page(&image, &png).await?;
        let region = page.region;
        let inset = ((region.right - region.left) / 10).max(1);
        self.target = Some(scan::pointer::Target {
            point: (region.right - inset, u32::midpoint(region.top, region.bottom)),
            pixels: image.dimensions(),
        });
        self.last_title = Some(title);
        Ok(page)
    }

    /// Tries the previous title area first, then searches the entire screenshot.
    async fn recognize_page(
        &self,
        image: &scan::hdv::Screenshot,
        png: &[u8],
    ) -> Result<(scan::hdv::TitleAnchor, scan::categories::CategoryPage)> {
        let program = &self.args.ocr_tool;
        let language = &self.args.language;
        if let Some(region) = self.last_title.and_then(|title| image.title_region(title)) {
            let crop = image.grayscale_crop(region)?;
            let result = scan::ocr::recognize_line(program, language, &crop).await?;
            if let Ok(title) = scan::hdv::find_title(&result.words, &result.lines) {
                let title = title.from_ocr_crop(region);
                match scan::categories::recognize(image, title, program, language).await {
                    Ok(page) => return Ok((title, page)),
                    Err(Error::Ocr(error)) => tracing::debug!(%error, "Cropped title did not locate the sidebar"),
                    Err(error) => return Err(error),
                }
            }
            tracing::debug!("Searching the full frame for the HDV title");
        }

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
        let page = scan::categories::recognize(image, title, program, language).await?;
        Ok((title, page))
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
        let title = self.last_title.ok_or_else(|| {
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
            scan::pointer::click(&output, title_target)?;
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
        tokio::task::spawn_blocking(move || scan::pointer::click(&output, target))
            .await
            .map_err(|error| Error::Input(format!("Wayland click task failed: {error}")))??;
        tokio::time::sleep(Duration::from_millis(250)).await;
        Ok(())
    }
}
