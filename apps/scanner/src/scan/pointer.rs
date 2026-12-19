//! Wayland pointer movement, scrolling, and checkbox clicks.

use std::{
    collections::HashMap,
    fmt::Display,
    io::ErrorKind,
    process::Command,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_output, wl_pointer, wl_registry},
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

use crate::{prelude::*, scan::focus::Game};

/// Positions and dimensions from the same full-output screenshot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Target {
    /// Point inside the category panel.
    pub point: (u32, u32),
    /// Physical pixel dimensions of the captured output.
    pub pixels: (u32, u32),
}

/// The direction of one vertical wheel step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Direction {
    /// Move toward the start of the list.
    Up,
    /// Move toward the end of the list.
    Down,
}

/// Moves the pointer to the category panel and sends twelve wheel notches.
pub(crate) fn scroll(game: &Game, target: Target, direction: Direction) -> Result<()> {
    let steps = match direction {
        Direction::Up => -12,
        Direction::Down => 12,
    };
    move_pointer(game, target, Action::Scroll(steps))
}

/// Moves the pointer to the results pane and sends eight downward wheel notches.
pub(crate) fn scroll_results(game: &Game, target: Target) -> Result<()> {
    move_pointer(game, target, Action::Scroll(8))
}

/// Action to send through the pointer that moved to the target.
#[derive(Clone, Copy)]
enum Action {
    /// Position only.
    Move,
    /// Wheel notches.
    Scroll(i32),
}

/// Position the pointer once and let wlrctl send the item clicks.
pub(crate) fn open_item(game: &Game, target: Target, single: bool) -> Result<()> {
    move_pointer(game, target, Action::Move)?;
    item_sequence(
        single,
        |button| click_at_pointer(game, button),
        thread::sleep,
    )
}

/// Allow the item highlight to settle. Stop immediately if a click fails.
fn item_sequence(
    single: bool,
    mut click: impl FnMut(&str) -> Result<()>,
    mut wait: impl FnMut(Duration),
) -> Result<()> {
    wait(Duration::from_millis(60));
    if !single {
        click("right")?;
        wait(Duration::from_millis(80));
    }
    click("left")
}

/// Wayland timestamps use a wrapping millisecond counter with an arbitrary origin.
fn timestamp() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    let millis = START.get_or_init(Instant::now).elapsed().as_millis();
    u32::try_from(millis & u128::from(u32::MAX)).unwrap_or_default()
}

/// Move to a target and left-click after the requested delay.
pub(crate) fn click(game: &Game, target: Target, settle_ms: u64) -> Result<()> {
    tracing::debug!(
        output = %game.output,
        point = ?target.point,
        screenshot_size = ?target.pixels,
        "Moving pointer to control"
    );
    move_pointer(game, target, Action::Move)?;
    tracing::debug!(wait_ms = settle_ms, "Wayland pointer move acknowledged");
    if settle_ms != 0 {
        thread::sleep(Duration::from_millis(settle_ms));
    }
    click_at_pointer(game, "left")
}

/// Recheck focus before a single control click.
fn click_at_pointer(game: &Game, button: &str) -> Result<()> {
    game.check()?;
    tracing::debug!("Running wlrctl pointer click {button}");
    let result = Command::new("wlrctl")
        .args(["pointer", "click", button])
        .output()
        .map_err(|error| {
            if error.kind() == ErrorKind::NotFound {
                Error::Input("clicking requires wlrctl on PATH".to_string())
            } else {
                Error::Io(error)
            }
        })?;
    let stderr = String::from_utf8_lossy(&result.stderr);
    tracing::debug!(
        status = %result.status,
        stderr = %stderr.trim(),
        "wlrctl finished"
    );
    if !result.status.success() {
        return Err(Error::Command {
            program: "wlrctl".to_string(),
            status: result.status.to_string(),
            stderr: stderr.trim().to_string(),
        });
    }
    Ok(())
}

/// Moves on the named Wayland output and optionally sends a wheel event.
fn move_pointer(game: &Game, target: Target, action: Action) -> Result<()> {
    let output_name = game.output.as_str();
    let (x, y) = target.point;
    let (width, height) = target.pixels;
    if x >= width || y >= height {
        return Err(Error::Input(
            "category pointer target is outside the screenshot".to_string(),
        ));
    }

    let connection = Connection::connect_to_env().map_err(wayland_error)?;
    let (globals, mut queue) =
        registry_queue_init::<RegistryState>(&connection).map_err(wayland_error)?;
    let handle = queue.handle();
    let manager: ZwlrVirtualPointerManagerV1 =
        globals.bind(&handle, 2..=2, ()).map_err(wayland_error)?;
    let outputs = globals.contents().with_list(|list| {
        list.iter()
            .filter(|global| global.interface == "wl_output" && global.version >= 4)
            .map(|global| {
                let output: wl_output::WlOutput =
                    globals
                        .registry()
                        .bind(global.name, 4, &handle, global.name);
                (global.name, output)
            })
            .collect::<Vec<_>>()
    });
    let mut state = RegistryState::default();
    queue.roundtrip(&mut state).map_err(wayland_error)?;
    let (id, output) = outputs
        .iter()
        .find(|(id, _)| {
            state
                .outputs
                .get(id)
                .is_some_and(|info| info.name.as_deref() == Some(output_name))
        })
        .ok_or_else(|| Error::Input(format!("Wayland output '{output_name}' is unavailable")))?;
    if !state
        .outputs
        .get(id)
        .is_some_and(|info| info.normal_transform)
    {
        return Err(Error::Input(format!(
            "auto-scroll requires an unrotated, unmirrored output ('{output_name}')"
        )));
    }

    game.check()?;
    let pointer = manager.create_virtual_pointer_with_output(None, Some(output), &handle, ());
    pointer.motion_absolute(timestamp(), x, y, width, height);
    pointer.frame();

    if let Action::Scroll(steps) = action {
        pointer.axis_source(wl_pointer::AxisSource::Wheel);
        pointer.axis_discrete(
            timestamp(),
            wl_pointer::Axis::VerticalScroll,
            f64::from(steps) * 15.0,
            steps,
        );
        pointer.frame();
    }
    queue.roundtrip(&mut state).map_err(wayland_error)?;
    pointer.destroy();
    Ok(())
}

/// Metadata needed to match a Wayland output to its Niri connector name.
#[derive(Default)]
struct OutputState {
    /// Connector name reported by `wl_output`.
    name: Option<String>,
    /// Whether screenshot axes match the untransformed output axes.
    normal_transform: bool,
}

/// Output metadata collected during registry setup.
#[derive(Default)]
struct RegistryState {
    /// Metadata keyed by the registry's output identifier.
    outputs: HashMap<u32, OutputState>,
}

impl Dispatch<wl_output::WlOutput, u32> for RegistryState {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let output = state.outputs.entry(*id).or_default();
        match event {
            wl_output::Event::Name { name } => output.name = Some(name),
            wl_output::Event::Geometry { transform, .. } => {
                output.normal_transform = transform == WEnum::Value(wl_output::Transform::Normal);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for RegistryState {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

wayland_client::delegate_noop!(RegistryState: ignore ZwlrVirtualPointerManagerV1);
wayland_client::delegate_noop!(RegistryState: ignore ZwlrVirtualPointerV1);

/// Adds the operation to Wayland errors surfaced by the scanner.
fn wayland_error(error: impl Display) -> Error {
    Error::Input(format!("Wayland pointer action failed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_click_order() -> Result<()> {
        for (single, expected) in [(false, &["right", "left"][..]), (true, &["left"][..])] {
            let mut events = Vec::new();
            item_sequence(
                single,
                |button| {
                    events.push(button.to_owned());
                    Ok(())
                },
                |_| {},
            )?;
            assert_eq!(events, expected);
        }
        Ok(())
    }

    #[test]
    fn failed_right_click_cancels_left_click() {
        let mut events = Vec::new();
        let result = item_sequence(
            false,
            |button| {
                events.push(button.to_owned());
                Err(Error::Input("focus lost".into()))
            },
            |_| {},
        );
        assert!(result.is_err());
        assert_eq!(events, ["right"]);
    }
}
