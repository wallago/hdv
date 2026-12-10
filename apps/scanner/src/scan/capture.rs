//! Wayland screenshot capture and Niri window/output discovery.

use std::{io::Read, path::Path};

use serde::Serialize;
use serde_json::Value;
use tokio::process::Command;

use crate::prelude::*;

/// Metadata for a window exposed by Niri.
#[derive(Clone, Debug, Serialize)]
struct WindowInfo {
    /// Stable identifier of the window while it remains open.
    id: u64,
    /// Window title, when provided by the application.
    title: Option<String>,
    /// Application ID, when provided by the Wayland client.
    app_id: Option<String>,
    /// Workspace containing the window.
    workspace_id: Option<u64>,
    /// Niri's layout information for the window.
    layout: Value,
}

/// Logical geometry for a connected Niri output.
#[derive(Clone, Debug, Serialize)]
struct OutputInfo {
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

/// Workspace information needed to resolve a window's output.
#[derive(Clone, Debug)]
struct WorkspaceInfo {
    /// Stable workspace identifier.
    id: u64,
    /// Connector name of the output showing this workspace.
    output: Option<String>,
    /// Whether this workspace is currently visible.
    is_active: bool,
}

/// The logical desktop rectangle represented by a targeted capture.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CaptureGeometry {
    /// Global logical x origin.
    x: i32,
    /// Global logical y origin.
    y: i32,
    /// Logical width.
    width: u32,
    /// Logical height.
    height: u32,
}

impl CaptureGeometry {
    /// Maps a screenshot point to the global Wayland logical coordinate plane.
    pub(crate) fn logical_point(
        self,
        pixels: (u32, u32),
        point: (f64, f64),
    ) -> Option<(f64, f64)> {
        let (width, height) = (f64::from(pixels.0), f64::from(pixels.1));
        if self.width == 0
            || self.height == 0
            || !(0.0..width).contains(&point.0)
            || !(0.0..height).contains(&point.1)
        {
            return None;
        }
        Some((
            f64::from(self.x) + point.0 * f64::from(self.width) / width,
            f64::from(self.y) + point.1 * f64::from(self.height) / height,
        ))
    }

    /// Formats the logical rectangle for `grim -g`.
    fn grim_region(self) -> String {
        format!("{},{} {}x{}", self.x, self.y, self.width, self.height)
    }
}

/// Captures a screenshot using `grim`, optionally restricting it to a Niri output or window.
///
/// # Errors
///
/// Returns an error if Niri or grim cannot be started, the requested target cannot be found,
/// or an external command exits unsuccessfully.
pub(crate) async fn capture(
    program: &str,
    niri: &str,
    destination: &Path,
    output: Option<&str>,
    window_match: Option<&str>,
) -> Result<Option<CaptureGeometry>> {
    let mut command = Command::new(program);

    let geometry = if let Some(window_match) = window_match {
        let geometry = window_geometry(niri, window_match).await?;
        command.arg("-g").arg(geometry.grim_region());
        Some(geometry)
    } else if let Some(output) = output {
        let connected = outputs(niri).await?;
        let Some(target) = connected.iter().find(|candidate| candidate.name == output) else {
            let names = connected
                .iter()
                .map(|candidate| candidate.name.as_str())
                .collect::<Vec<_>>();
            return Err(Error::Input(format!(
                "output '{output}' was not found; connected outputs: {}",
                names.join(", ")
            )));
        };
        command.arg("-o").arg(output);
        Some(CaptureGeometry {
            x: target.x,
            y: target.y,
            width: target.width,
            height: target.height,
        })
    } else {
        None
    };

    let result = command.arg(destination).output().await?;
    ensure_success(program, result.status, &result.stderr)?;
    tracing::info!("Screenshot saved to {}", destination.display());
    Ok(geometry)
}

/// Reads the physical pixel dimensions from the PNG written by `grim`.
pub(crate) fn png_dimensions(path: &Path) -> Result<(u32, u32)> {
    let mut header = [0; 24];
    std::fs::File::open(path)?.read_exact(&mut header)?;
    let [137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
        w0, w1, w2, w3, h0, h1, h2, h3] = header
    else {
        return Err(Error::Input(format!("{} has an invalid PNG header", path.display())));
    };
    let width = u32::from_be_bytes([w0, w1, w2, w3]);
    let height = u32::from_be_bytes([h0, h1, h2, h3]);
    if width == 0 || height == 0 {
        return Err(Error::Input(format!("{} has invalid PNG dimensions", path.display())));
    }
    Ok((width, height))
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

/// Resolves a case-insensitive title/app-id query to logical capture geometry.
async fn window_geometry(niri: &str, query: &str) -> Result<CaptureGeometry> {
    let windows = windows(niri).await?;
    let query = query.to_lowercase();
    let matches = windows
        .into_iter()
        .filter(|window| {
            window
                .title
                .as_deref()
                .into_iter()
                .chain(window.app_id.as_deref())
                .any(|value| value.to_lowercase().contains(&query))
        })
        .collect::<Vec<_>>();

    let window = match matches.as_slice() {
        [] => {
            return Err(Error::Input(format!(
                "no Niri window matched '{query}'; run hdv-scan --list-windows"
            )));
        }
        [window] => window,
        many => {
            let descriptions = many
                .iter()
                .map(|window| {
                    format!(
                        "id={} app_id={} title={}",
                        window.id,
                        window.app_id.as_deref().unwrap_or(""),
                        window.title.as_deref().unwrap_or("")
                    )
                })
                .collect::<Vec<_>>();
            return Err(Error::Input(format!(
                "window match '{query}' is ambiguous: {}",
                descriptions.join("; ")
            )));
        }
    };

    let workspace_id = window.workspace_id.ok_or_else(|| {
        Error::Input(format!(
            "window {} is not assigned to a workspace",
            window.id
        ))
    })?;
    let workspaces = workspaces(niri).await?;
    let workspace = workspaces
        .iter()
        .find(|workspace| workspace.id == workspace_id)
        .ok_or_else(|| Error::Input(format!("workspace {workspace_id} was not found")))?;

    if !workspace.is_active {
        return Err(Error::Input(format!(
            "window {} is on an inactive workspace; switch to its workspace before capture",
            window.id
        )));
    }

    let output_name = workspace.output.as_deref().ok_or_else(|| {
        Error::Input(format!(
            "workspace {workspace_id} is not attached to an output"
        ))
    })?;
    let target_output = outputs(niri)
        .await?
        .into_iter()
        .find(|output| output.name == output_name)
        .ok_or_else(|| Error::Input(format!("output '{output_name}' was not found")))?;

    let tile_position = pair_f64(&window.layout, "tile_pos_in_workspace_view").ok_or_else(|| {
        Error::Input(format!(
            "Niri did not expose a visible tile position for window {}; \
             use --output {output_name} instead",
            window.id
        ))
    })?;
    let offset = pair_f64(&window.layout, "window_offset_in_tile").ok_or_else(|| {
        Error::Input(format!(
            "Niri did not expose the window offset for window {}",
            window.id
        ))
    })?;
    let size = pair_i32(&window.layout, "window_size").ok_or_else(|| {
        Error::Input(format!(
            "Niri did not expose the window size for window {}",
            window.id
        ))
    })?;

    let x = round_i32(f64::from(target_output.x) + tile_position.0 + offset.0)?;
    let y = round_i32(f64::from(target_output.y) + tile_position.1 + offset.1)?;
    let width = size.0;
    let height = size.1;
    if width <= 0 || height <= 0 {
        return Err(Error::Input(format!(
            "window {} has an invalid size",
            window.id
        )));
    }

    tracing::debug!(
        window_id = window.id,
        output = target_output.name,
        x,
        y,
        width,
        height,
        "Resolved Niri window geometry"
    );
    Ok(CaptureGeometry {
        x,
        y,
        width: width.unsigned_abs(),
        height: height.unsigned_abs(),
    })
}

/// Queries and parses the Niri windows response.
async fn windows(niri: &str) -> Result<Vec<WindowInfo>> {
    let value = response_payload(niri_json(niri, "windows").await?, "Windows");
    let values = value.as_array().ok_or_else(|| {
        Error::Input("Niri returned an unexpected windows response".to_string())
    })?;

    values
        .iter()
        .map(|value| {
            Ok(WindowInfo {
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

/// Queries and parses the Niri workspaces response.
async fn workspaces(niri: &str) -> Result<Vec<WorkspaceInfo>> {
    let value = response_payload(niri_json(niri, "workspaces").await?, "Workspaces");
    let values = value.as_array().ok_or_else(|| {
        Error::Input("Niri returned an unexpected workspaces response".to_string())
    })?;

    values
        .iter()
        .map(|value| {
            Ok(WorkspaceInfo {
                id: value
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| Error::Input("Niri workspace is missing its id".to_string()))?,
                output: value
                    .get("output")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                is_active: value
                    .get("is_active")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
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
async fn niri_json(niri: &str, request: &str) -> Result<Value> {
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
fn response_payload(value: Value, key: &str) -> Value {
    let value = value.get("Ok").cloned().unwrap_or(value);
    value.get(key).cloned().unwrap_or(value)
}

/// Reads a two-element floating-point tuple from a JSON object.
fn pair_f64(value: &Value, key: &str) -> Option<(f64, f64)> {
    let pair = value.get(key)?.as_array()?;
    Some((pair.first()?.as_f64()?, pair.get(1)?.as_f64()?))
}

/// Reads a two-element integer tuple from a JSON object.
fn pair_i32(value: &Value, key: &str) -> Option<(i32, i32)> {
    let pair = value.get(key)?.as_array()?;
    Some((
        i32::try_from(pair.first()?.as_i64()?).ok()?,
        i32::try_from(pair.get(1)?.as_i64()?).ok()?,
    ))
}

/// Rounds a logical coordinate and rejects values outside `grim`'s integer range.
#[allow(clippy::cast_possible_truncation)]
fn round_i32(value: f64) -> Result<i32> {
    if !value.is_finite() || value < f64::from(i32::MIN) || value > f64::from(i32::MAX) {
        return Err(Error::Input(
            "resolved window geometry is outside the supported coordinate range".to_string(),
        ));
    }
    Ok(value.round() as i32)
}

/// Converts a failed external command into a scanner error.
fn ensure_success(
    program: &str,
    status: std::process::ExitStatus,
    stderr: &[u8],
) -> Result<()> {
    if status.success() {
        return Ok(());
    }
    Err(Error::Command {
        program: program.to_string(),
        status: status
            .code()
            .map_or_else(|| "terminated by signal".to_string(), |code| code.to_string()),
        stderr: String::from_utf8_lossy(stderr).trim().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn unwraps_niri_ipc_response() {
        let value = serde_json::json!({"Ok": {"Windows": [{"id": 7}]}});
        assert_eq!(
            response_payload(value, "Windows"),
            serde_json::json!([{"id": 7}])
        );
    }

    #[test]
    fn reads_window_position_and_size_pairs() {
        let value = serde_json::json!({
            "tile_pos_in_workspace_view": [120.5, 20.0],
            "window_offset_in_tile": [4.0, 6.0],
            "window_size": [1280, 720]
        });
        assert_eq!(
            pair_f64(&value, "tile_pos_in_workspace_view"),
            Some((120.5, 20.0))
        );
        assert_eq!(
            pair_f64(&value, "window_offset_in_tile"),
            Some((4.0, 6.0))
        );
        assert_eq!(pair_i32(&value, "window_size"), Some((1280, 720)));
    }

    #[test]
    fn rejects_out_of_range_window_coordinates() {
        assert!(round_i32(f64::INFINITY).is_err());
        assert!(round_i32(f64::from(i32::MAX) * 2.0).is_err());
    }

    #[test]
    fn maps_fractionally_scaled_pixels_from_a_negative_origin() {
        let geometry = CaptureGeometry {
            x: -1920,
            y: -1152,
            width: 800,
            height: 600,
        };
        assert_eq!(
            geometry.logical_point((1000, 750), (250.0, 375.0)),
            Some((-1720.0, -852.0))
        );
        assert_eq!(geometry.logical_point((1000, 750), (1000.0, 0.0)), None);
        assert_eq!(geometry.logical_point((0, 750), (0.0, 0.0)), None);
    }
}
