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

/// Send a configured number of wheel notches in the requested direction.
pub(crate) fn scroll(game: &Game, target: Target, direction: Direction, notches: u8) -> Result<()> {
    let steps = i32::from(notches);
    let steps = match direction {
        Direction::Up => -steps,
        Direction::Down => steps,
    };
    move_pointer(game, target, Action::Scroll(steps))
}

/// Rest the pointer on a target without clicking or scrolling.
pub(crate) fn park(game: &Game, target: Target) -> Result<()> {
    move_pointer(game, target, Action::Move)
}

/// Action to send through the pointer that moved to the target.
#[derive(Clone, Copy)]
enum Action {
    /// Position only.
    Move,
    /// Wheel notches.
    Scroll(i32),
}

/// Query or position the mouse on the specific X server selected in Niri.
fn x_query(number: u32, args: &[&str]) -> Result<String> {
    let output = Command::new("xdotool")
        .env("DISPLAY", format!(":{number}"))
        .args(args)
        .output()?;
    super::capture::ensure_success("xdotool", output.status, &output.stderr)?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Absolute screenshot coordinates require a full-size Xwayland desktop.
fn check_geometry(geometry: &str, pixels: (u32, u32)) -> Result<()> {
    if geometry.trim() != format!("{} {}", pixels.0, pixels.1) {
        return Err(Error::Input(format!(
            "Xwayland size {geometry} differs from screenshot {pixels:?}. Use fullscreen Xwayland"
        )));
    }
    Ok(())
}

/// Read the X server's cursor position independently of the Wayland move.
fn cursor_position(text: &str) -> Option<(u32, u32)> {
    let field = |key| {
        text.lines()
            .find_map(|line| line.strip_prefix(key))?
            .parse::<u32>()
            .ok()
    };
    Some((field("X=")?, field("Y=")?))
}

/// Hold X11 button 1 for the configured interval using separate xdotool processes.
/// Always attempt release after dispatching the press, including on command failure.
fn send_item_click(
    display: Option<u32>,
    hold_ms: u64,
    mut send: impl FnMut(Command) -> Result<()>,
    wait: impl FnOnce(Duration),
) -> Result<()> {
    let Some(number) = display else {
        return send(wayland_click());
    };
    let button = |action: &str| {
        let mut command = Command::new("xdotool");
        command
            .env("DISPLAY", format!(":{number}"))
            .args([action, "1"]);
        command
    };
    let pressed = send(button("mousedown"));
    if pressed.is_ok() {
        wait(Duration::from_millis(hold_ms));
    }
    let released = send(button("mouseup"));
    pressed.and(released)
}

/// Wayland timestamps use a wrapping millisecond counter with an arbitrary origin.
fn timestamp() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    let millis = START.get_or_init(Instant::now).elapsed().as_millis();
    u32::try_from(millis & u128::from(u32::MAX)).unwrap_or_default()
}

/// Move to a target and left-click after the requested delay.
pub(crate) fn click(game: &Game, target: Target, settle_ms: u64, hold_ms: u64) -> Result<()> {
    timed_click(game, target, settle_ms, hold_ms).map(drop)
}

/// Timestamp immediately before the press, after settling and focus checks.
/// This uses the same epoch and units as libpcap.
pub(crate) fn timed_click(
    game: &Game,
    target: Target,
    settle_ms: u64,
    hold_ms: u64,
) -> Result<u128> {
    move_pointer(game, target, Action::Move)?;
    if let Some(number) = game.x_display {
        check_geometry(&x_query(number, &["getdisplaygeometry"])?, target.pixels)?;
        game.check()?;
        let (x, y) = target.point;
        x_query(number, &["mousemove", &x.to_string(), &y.to_string()])?;
    }
    thread::sleep(Duration::from_millis(settle_ms));
    if let Some(number) = game.x_display {
        let position = x_query(number, &["getmouselocation", "--shell"])?;
        if cursor_position(&position) != Some(target.point) {
            return Err(Error::Input(
                "Xwayland pointer moved away from the target. Click cancelled".into(),
            ));
        }
    }
    game.check()?;
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    send_item_click(game.x_display, hold_ms, run_click, thread::sleep)?;
    Ok(at)
}

/// Native Wayland windows use the compositor's left button.
fn wayland_click() -> Command {
    let mut command = Command::new("wlrctl");
    command.args(["pointer", "click", "left"]);
    command
}

/// Report input failures without attempting a second click.
fn run_click(mut command: Command) -> Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let result = command.output().map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            Error::Input(format!("clicking requires {program} on PATH"))
        } else {
            Error::Io(error)
        }
    })?;
    let stderr = String::from_utf8_lossy(&result.stderr);
    if !result.status.success() {
        return Err(Error::Command {
            program,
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
    fn reads_x_cursor_without_confusing_window_or_screen() {
        assert_eq!(
            cursor_position("WINDOW=9\nY=264\nX=1084\nSCREEN=0"),
            Some((1084, 264))
        );
        assert_eq!(cursor_position("X=1084"), None);
        assert!(check_geometry("1920 1080\n", (1920, 1080)).is_ok());
        assert!(check_geometry("1280 720", (1920, 1080)).is_err());
    }

    #[test]
    fn nested_item_uses_selected_display_and_one_held_left_click() -> Result<()> {
        let mut events = Vec::new();
        let mut held = Duration::ZERO;
        send_item_click(
            Some(7),
            65,
            |command| {
                assert_eq!(command.get_program(), "xdotool");
                assert!(
                    command
                        .get_envs()
                        .any(|(key, value)| key == "DISPLAY" && value == Some(":7".as_ref()))
                );
                events.push(
                    command
                        .get_args()
                        .map(|arg| arg.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                );
                Ok(())
            },
            |duration| held = duration,
        )?;
        assert_eq!(held, Duration::from_millis(65));
        assert_eq!(events, [["mousedown", "1"], ["mouseup", "1"]]);
        Ok(())
    }

    #[test]
    fn release_is_attempted_even_after_a_failed_press() {
        let mut released = false;
        let result = send_item_click(
            Some(1),
            65,
            |command| {
                if command.get_args().eq(["mouseup", "1"]) {
                    released = true;
                    Ok(())
                } else {
                    Err(Error::Input("press failed".into()))
                }
            },
            |_| {},
        );
        assert!(result.is_err() && released);
    }

    #[test]
    fn native_wayland_clicks_once() -> Result<()> {
        let mut count = 0;
        send_item_click(
            None,
            65,
            |command| {
                count += 1;
                assert_eq!(command.get_program(), "wlrctl");
                assert!(command.get_args().eq(["pointer", "click", "left"]));
                Ok(())
            },
            |_| {},
        )?;
        assert_eq!(count, 1);
        Ok(())
    }
}
