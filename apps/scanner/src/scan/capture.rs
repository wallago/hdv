//! Wayland screenshot capture and Niri window/output discovery.

use serde::Serialize;
use serde_json::Value;
use tokio::process::Command;

use crate::{prelude::*, scan::hdv::Rect};

/// Metadata for a window exposed by Niri.
#[derive(Clone, Debug, Default, Serialize)]
pub(super) struct WindowInfo {
    /// Stable identifier of the window while it remains open.
    pub(super) id: u64,
    /// Client process reported by Niri, used to identify nested X servers.
    pub(super) pid: Option<u32>,
    /// Window title, when provided by the application.
    pub(super) title: Option<String>,
    /// Application ID, when provided by the Wayland client.
    pub(super) app_id: Option<String>,
    /// Workspace containing the window.
    pub(super) workspace_id: Option<u64>,
    /// Niri's layout information for the window.
    layout: Value,
}

/// Logical geometry for a connected Niri output.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct OutputInfo {
    /// Connector name, such as DP-1.
    name: String,
    /// Output origin on Niri's global logical coordinate plane.
    x: i32,
    /// Output origin on Niri's global logical coordinate plane.
    y: i32,
    /// Output width in logical pixels.
    width: u32,
    /// Output height in logical pixels.
    height: u32,
}

/// Captures a named Wayland output and returns its PNG bytes.
pub(crate) async fn capture_output(program: &str, output: &str) -> Result<Vec<u8>> {
    capture_png(program, "-o", output).await
}

/// Captures a region in global logical Wayland coordinates.
pub(crate) async fn capture_region(program: &str, geometry: &str) -> Result<Vec<u8>> {
    capture_png(program, "-g", geometry).await
}

/// Captures an uncompressed PNG and logs capture time.
async fn capture_png(program: &str, selector: &str, area: &str) -> Result<Vec<u8>> {
    let started = std::time::Instant::now();
    let result = Command::new(program)
        .args([selector, area, "-t", "png", "-l", "0", "-"])
        .output()
        .await?;
    ensure_success(program, result.status, &result.stderr)?;
    if result.stdout.is_empty() {
        return Err(Error::Input(format!(
            "capture of '{area}' returned an empty image"
        )));
    }
    tracing::debug!(
        selector,
        area,
        elapsed_ms = started.elapsed().as_millis(),
        "Captured screenshot"
    );
    Ok(result.stdout)
}

/// Finds the logical geometry of the selected output.
pub(crate) async fn output_geometry(niri: &str, name: &str) -> Result<OutputInfo> {
    outputs(niri)
        .await?
        .into_iter()
        .find(|output| output.name == name)
        .ok_or_else(|| Error::Input(format!("Niri did not report geometry for '{name}'")))
}

impl OutputInfo {
    /// Output-local dimensions in the compositor's coordinate space.
    pub(crate) fn logical_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Converts a screenshot rectangle to an enclosing logical capture region.
    pub(crate) fn region_geometry(&self, rect: Rect, pixels: (u32, u32)) -> Option<String> {
        let (width, height) = pixels;
        if width == 0
            || height == 0
            || self.width == 0
            || self.height == 0
            || rect.left >= rect.right
            || rect.top >= rect.bottom
            || rect.right > width
            || rect.bottom > height
        {
            return None;
        }

        let left = u64::from(rect.left) * u64::from(self.width) / u64::from(width);
        let top = u64::from(rect.top) * u64::from(self.height) / u64::from(height);
        let right = (u64::from(rect.right) * u64::from(self.width)).div_ceil(u64::from(width));
        let bottom = (u64::from(rect.bottom) * u64::from(self.height)).div_ceil(u64::from(height));
        let x = i64::from(self.x) + i64::try_from(left).ok()?;
        let y = i64::from(self.y) + i64::try_from(top).ok()?;
        Some(format!("{x},{y} {}x{}", right - left, bottom - top))
    }
}

/// Prints connected outputs and their logical geometry as JSON.
///
/// # Errors
///
/// Returns an error if Niri IPC cannot be queried or its response is malformed.
#[allow(clippy::print_stdout)]
pub(crate) async fn list_outputs(niri: &str) -> Result<()> {
    let connected = outputs(niri).await?;
    let json = serde_json::to_string_pretty(&connected)
        .map_err(|error| Error::Input(format!("could not encode outputs: {error}")))?;
    println!("{json}");
    Ok(())
}

/// Prints Niri windows as JSON.
///
/// # Errors
///
/// Returns an error if Niri IPC cannot be queried or its response is malformed.
#[allow(clippy::print_stdout)]
pub(crate) async fn list_windows(niri: &str) -> Result<()> {
    let windows = windows(niri).await?;
    let json = serde_json::to_string_pretty(&windows)
        .map_err(|error| Error::Input(format!("could not encode windows: {error}")))?;
    println!("{json}");
    Ok(())
}

/// Queries and parses the Niri windows response.
pub(super) async fn windows(niri: &str) -> Result<Vec<WindowInfo>> {
    let value = response_payload(niri_json(niri, "windows").await?, "Windows");
    let values = value
        .as_array()
        .ok_or_else(|| Error::Input("Niri returned an unexpected windows response".to_string()))?;

    values
        .iter()
        .map(|value| {
            Ok(WindowInfo {
                pid: value
                    .get("pid")
                    .and_then(Value::as_u64)
                    .and_then(|id| u32::try_from(id).ok()),
                id: value
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| Error::Input("Niri window is missing its id".to_string()))?,
                title: value
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                app_id: value
                    .get("app_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                workspace_id: value.get("workspace_id").and_then(Value::as_u64),
                layout: value.get("layout").cloned().unwrap_or(Value::Null),
            })
        })
        .collect()
}

/// Queries connected outputs and retains those with logical geometry.
async fn outputs(niri: &str) -> Result<Vec<OutputInfo>> {
    let value = response_payload(niri_json(niri, "outputs").await?, "Outputs");
    let values = value
        .as_object()
        .ok_or_else(|| Error::Input("Niri returned an unexpected outputs response".to_string()))?;

    let mut connected = Vec::new();
    for (name, value) in values {
        let Some(logical) = value.get("logical").filter(|value| !value.is_null()) else {
            continue;
        };
        connected.push(OutputInfo {
            name: name.clone(),
            x: logical
                .get("x")
                .and_then(Value::as_i64)
                .and_then(|value| i32::try_from(value).ok())
                .unwrap_or_default(),
            y: logical
                .get("y")
                .and_then(Value::as_i64)
                .and_then(|value| i32::try_from(value).ok())
                .unwrap_or_default(),
            width: logical
                .get("width")
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or_default(),
            height: logical
                .get("height")
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .unwrap_or_default(),
        });
    }
    connected.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(connected)
}

/// Runs a Niri IPC query and parses its JSON response.
pub(super) async fn niri_json(niri: &str, request: &str) -> Result<Value> {
    let result = Command::new(niri)
        .arg("msg")
        .arg("--json")
        .arg(request)
        .output()
        .await?;
    ensure_success(niri, result.status, &result.stderr)?;
    serde_json::from_slice(&result.stdout)
        .map_err(|error| Error::Input(format!("could not parse Niri {request} response: {error}")))
}

/// Unwraps the optional IPC envelope and named response variant.
pub(super) fn response_payload(value: Value, key: &str) -> Value {
    let value = value.get("Ok").cloned().unwrap_or(value);
    value.get(key).cloned().unwrap_or(value)
}

/// Converts a failed external command into a scanner error.
pub(super) fn ensure_success(
    program: &str,
    status: std::process::ExitStatus,
    stderr: &[u8],
) -> Result<()> {
    if status.success() {
        return Ok(());
    }
    Err(Error::Command {
        program: program.to_string(),
        status: status.code().map_or_else(
            || "terminated by signal".to_string(),
            |code| code.to_string(),
        ),
        stderr: String::from_utf8_lossy(stderr).trim().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn converts_a_region_on_a_fractionally_scaled_output_at_a_negative_origin() {
        let output = OutputInfo {
            name: "DP-2".to_string(),
            x: -1920,
            y: -1152,
            width: 2048,
            height: 1152,
        };
        let rect = Rect {
            left: 1221,
            top: 335,
            right: 1375,
            bottom: 356,
        };
        assert_eq!(
            output.region_geometry(rect, (2560, 1440)).as_deref(),
            Some("-944,-884 124x17")
        );
        assert_eq!(output.region_geometry(rect, (1000, 1440)), None);
    }

    #[test]
    fn unwraps_niri_ipc_response() {
        let value = serde_json::json!({"Ok": {"Windows": [{"id": 7}]}});
        assert_eq!(
            response_payload(value, "Windows"),
            serde_json::json!([{"id": 7}])
        );
    }
}
