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

/// Cursor placement and button delivery can use different protocols.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ItemInput {
    /// Use only Wayland.
    Wayland,
    /// Verify the X cursor but deliver the click via the compositor.
    XMove,
    /// Use X for both cursor correction and button events.
    XClick,
}

/// Allow fractional scaling to round the physical cursor by a pixel or two.
fn near(a: (u32, u32), b: (u32, u32)) -> bool {
    a.0.abs_diff(b.0) <= 2 && a.1.abs_diff(b.1) <= 2
}

/// Retry with logical extents only when X reports the expected scaled-down point.
/// An arbitrary offset or a point outside the logical desktop is unsafe to correct.
fn needs_scale_retry(target: Target, logical: (u32, u32), actual: (u32, u32)) -> Result<bool> {
    if near(target.point, actual) {
        return Ok(false);
    }
    let (x, y) = target.point;
    let (w, h) = target.pixels;
    let (lw, lh) = logical;
    if x < lw && y < lh && lw < w && lh < h {
        let scale = |p, size, extent| {
            u32::try_from(u64::from(p) * u64::from(size) / u64::from(extent)).unwrap_or_default()
        };
        if near((scale(x, lw, w), scale(y, lh, h)), actual) {
            return Ok(true);
        }
    }
    Err(Error::Input(format!(
        "Observed X cursor {actual:?} does not match target {target:?} or logical scaling {logical:?}. Click cancelled"
    )))
}

/// Read only after Xwayland has had time to process the compositor motion.
fn read_cursor(number: u32) -> Result<(u32, u32)> {
    thread::sleep(Duration::from_millis(80));
    cursor_position(&x_query(number, &["getmouselocation", "--shell"])?)
        .ok_or_else(|| Error::Input("Could not read Xwayland cursor".into()))
}

/// Place the pointer on the selected row before the probe checks its contents.
pub(crate) fn hover_item(
    game: &Game,
    target: Target,
    input: ItemInput,
    probe: bool,
    logical: (u32, u32),
) -> Result<()> {
    let display = item_display(game.x_display, input != ItemInput::Wayland)?;
    move_pointer(game, target, Action::Move)?;
    if let Some(number) = display {
        let geometry = x_query(number, &["getdisplaygeometry"])?;
        check_geometry(&geometry, target.pixels)?;
        let actual = read_cursor(number)?;
        tracing::info!(requested = ?target.point, ?actual, ?logical, "Xwayland cursor after Wayland move");
        if input == ItemInput::XMove {
            if needs_scale_retry(target, logical, actual)? {
                move_pointer(
                    game,
                    Target {
                        pixels: logical,
                        ..target
                    },
                    Action::Move,
                )?;
                let corrected = read_cursor(number)?;
                tracing::info!(requested = ?target.point, ?corrected, "Cursor after Wayland scale correction");
                if !near(target.point, corrected) {
                    return Err(Error::Input(format!(
                        "Wayland correction missed {:?} at {corrected:?}. Click cancelled",
                        target.point
                    )));
                }
            }
        } else {
            game.check()?;
            let (x, y) = target.point;
            x_query(number, &["mousemove", &x.to_string(), &y.to_string()])?;
        }
    }
    let settle_ms = if probe { 5000 } else { 350 };
    tracing::info!(point = ?target.point, ?input, settle_ms, "Waiting before one item left-click");
    thread::sleep(Duration::from_millis(settle_ms));
    Ok(())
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
            "Xwayland size {geometry} differs from screenshot {pixels:?}. Use fullscreen or omit the X11 option"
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

/// Refuse an explicit X11 click at a different point. Wayland probes only report X coordinates.
pub(crate) fn click_item(game: &Game, target: Target, input: ItemInput, probe: bool) -> Result<()> {
    let display = item_display(game.x_display, input != ItemInput::Wayland)?;
    if (probe || display.is_some())
        && let Some(number) = game.x_display
    {
        let observation = x_query(number, &["getmouselocation", "--shell"]);
        let actual = observation.as_deref().ok().and_then(cursor_position);
        tracing::info!(requested = ?target.point, ?actual, number, "Xwayland cursor before click");
        let verified = match input {
            ItemInput::XMove => actual.is_some_and(|point| near(target.point, point)),
            ItemInput::XClick => actual == Some(target.point),
            ItemInput::Wayland => true,
        };
        if !verified {
            return Err(Error::Input(format!(
                "Xwayland cursor {actual:?} missed {:?}. Click cancelled",
                target.point
            )));
        }
    }
    game.check()?;
    send_item_click(input, display, run_click, thread::sleep)
}

/// Never silently substitute an input backend during a diagnostic run.
fn item_display(display: Option<u32>, x11: bool) -> Result<Option<u32>> {
    match (x11, display) {
        (false, _) => Ok(None),
        (true, Some(number)) => Ok(Some(number)),
        (true, None) => Err(Error::Input(
            "X11 input requires a rootful Xwayland window".into(),
        )),
    }
}

/// Match the manual X11 test with separate processes and a held left button.
/// Always attempt release after dispatching the press, including on command failure.
fn send_item_click(
    input: ItemInput,
    display: Option<u32>,
    mut send: impl FnMut(Command) -> Result<()>,
    wait: impl FnOnce(Duration),
) -> Result<()> {
    if input != ItemInput::XClick {
        return send(wayland_click());
    }
    let number = display.ok_or_else(|| Error::Input("Missing X11 display".into()))?;
    let button = |action: &str| {
        let mut command = Command::new("xdotool");
        command
            .env("DISPLAY", format!(":{number}"))
            .args([action, "1"]);
        command
    };
    let pressed = send(button("mousedown"));
    if pressed.is_ok() {
        wait(Duration::from_millis(500));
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
    game.check()?;
    run_click(wayland_click())
}

/// Controls and native Wayland items use the compositor's left button.
fn wayland_click() -> Command {
    let mut command = Command::new("wlrctl");
    command.args(["pointer", "click", "left"]);
    command
}

/// Report input failures without attempting a second click.
fn run_click(mut command: Command) -> Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    tracing::debug!(?command, "Sending left-click");
    let result = command.output().map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            Error::Input(format!("clicking requires {program} on PATH"))
        } else {
            Error::Io(error)
        }
    })?;
    let stderr = String::from_utf8_lossy(&result.stderr);
    tracing::debug!(
        status = %result.status,
        stderr = %stderr.trim(),
        %program, "Click command finished"
    );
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
    fn corrects_fractional_scale_only_when_observed() -> Result<()> {
        let logical = (1600, 900);
        let mut target = Target {
            point: (1084, 317),
            pixels: (1920, 1080),
        };
        assert!(needs_scale_retry(target, logical, (903, 264))?);
        assert!(!needs_scale_retry(target, logical, target.point)?);
        target.point = (1084, 392);
        assert!(!needs_scale_retry(target, logical, (1083, 391))?);
        assert!(needs_scale_retry(target, logical, (903, 326))?);
        assert!(needs_scale_retry(target, logical, (700, 300)).is_err());
        target.point = (1700, 392);
        assert!(needs_scale_retry(target, logical, (1416, 326)).is_err());
        Ok(())
    }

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
            ItemInput::XClick,
            Some(7),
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
        assert_eq!(held, Duration::from_millis(500));
        assert_eq!(events, [["mousedown", "1"], ["mouseup", "1"]]);
        Ok(())
    }

    #[test]
    fn release_is_attempted_even_after_a_failed_press() {
        let mut released = false;
        let result = send_item_click(
            ItemInput::XClick,
            Some(1),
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
    fn nested_windows_default_to_wayland() -> Result<()> {
        assert_eq!(item_display(Some(1), false)?, None);
        assert_eq!(item_display(Some(1), true)?, Some(1));
        assert!(item_display(None, true).is_err());
        Ok(())
    }

    #[test]
    fn wayland_button_modes_click_once() -> Result<()> {
        for (input, display) in [(ItemInput::XMove, Some(1)), (ItemInput::Wayland, None)] {
            let mut count = 0;
            send_item_click(
                input,
                display,
                |command| {
                    count += 1;
                    assert_eq!(command.get_program(), "wlrctl");
                    assert!(command.get_args().eq(["pointer", "click", "left"]));
                    Ok(())
                },
                |_| {},
            )?;
            assert_eq!(count, 1);
        }
        Ok(())
    }
}
