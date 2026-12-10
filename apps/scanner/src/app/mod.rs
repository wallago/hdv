//! Main application.

use crate::{args::Args, prelude::*, scan};

/// Runs one screenshot/OCR pass.
///
/// # Errors
///
/// Returns an error if no input is selected or an external tool fails.
#[allow(clippy::print_stdout)]
pub(crate) async fn run(args: &Args) -> Result<()> {
    if args.list_outputs {
        return scan::capture::list_outputs(&args.niri_tool).await;
    }
    if args.list_windows {
        return scan::capture::list_windows(&args.niri_tool).await;
    }

    let (image, geometry) = if args.capture {
        let destination = args.save_image.as_deref().unwrap_or(&args.screenshot);
        let geometry = scan::capture::capture(
            &args.capture_tool,
            &args.niri_tool,
            destination,
            args.output.as_deref(),
            args.window.as_deref(),
        )
        .await?;
        (destination, geometry)
    } else if let Some(image) = args.image.as_deref() {
        (image, None)
    } else {
        return Err(Error::Input(
            "choose --image <PATH>, --capture, --list-outputs, or --list-windows".to_string(),
        ));
    };

    let result = scan::ocr::recognize(&args.ocr_tool, &args.language, image).await?;
    if args.detect_hdv {
        let title = scan::hdv::find_title(&result.words, &result.lines)?;
        if args.json {
            let logical_center = if let Some(geometry) = geometry {
                let pixels = scan::capture::png_dimensions(image)?;
                let center = (
                    f64::midpoint(f64::from(title.left), f64::from(title.right)),
                    f64::midpoint(f64::from(title.top), f64::from(title.bottom)),
                );
                geometry.logical_point(pixels, center)
            } else {
                None
            };
            let output = serde_json::to_string_pretty(&serde_json::json!({
                "title_anchor": title,
                "logical_center": logical_center.map(|(x, y)| serde_json::json!({ "x": x, "y": y })),
            }))
            .map_err(|error| Error::Ocr(format!("could not encode JSON: {error}")))?;
            println!("{output}");
        } else {
            println!(
                "Hôtel de vente title bounds ({}, {}) to ({}, {})",
                title.left, title.top, title.right, title.bottom
            );
        }
        return Ok(());
    }

    if args.json {
        let output = serde_json::to_string_pretty(&result)
            .map_err(|error| Error::Ocr(format!("could not encode JSON: {error}")))?;
        println!("{output}");
    } else {
        for line in result.lines {
            println!("{}", line.text);
        }
    }
    Ok(())
}
