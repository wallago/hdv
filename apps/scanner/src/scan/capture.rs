//! Wayland screenshot capture and Niri window/output discovery.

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

/// Captures a named Wayland output and returns its PNG bytes.
pub(crate) async fn capture_output(program: &str, output: &str) -> Result<Vec<u8>> {
    let result = Command::new(program)
        .args(["-o", output, "-t", "png", "-"])
        .output()
        .await?;
    ensure_success(program, result.status, &result.stderr)?;
    if result.stdout.is_empty() {
        return Err(Error::Input(format!("capture of '{output}' returned an empty image")));
    }
    Ok(result.stdout)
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

}
