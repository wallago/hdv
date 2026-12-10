//! Output-scoped Wayland wheel input.

use std::{collections::HashMap, fmt::Display};

use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_output, wl_pointer, wl_registry},
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

use crate::prelude::*;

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

/// The input sent after moving the pointer to the target.
#[derive(Clone, Copy)]
enum Action {
    /// Send a vertical wheel event.
    Scroll(Direction),
    /// Press and release the left mouse button.
    Click,
}

/// Moves the pointer to the category panel and sends four wheel notches.
pub(crate) fn scroll(output_name: &str, target: Target, direction: Direction) -> Result<()> {
    send(output_name, target, Action::Scroll(direction))
}

/// Clicks the center of a category checkbox.
pub(crate) fn click(output_name: &str, target: Target) -> Result<()> {
    send(output_name, target, Action::Click)
}

/// Sends one action on the named Wayland output.
fn send(output_name: &str, target: Target, action: Action) -> Result<()> {
    let (x, y) = target.point;
    let (width, height) = target.pixels;
    if x >= width || y >= height {
        return Err(Error::Input("category pointer target is outside the screenshot".to_string()));
    }

    let connection = Connection::connect_to_env().map_err(wayland_error)?;
    let (globals, mut queue) = registry_queue_init::<RegistryState>(&connection)
        .map_err(wayland_error)?;
    let handle = queue.handle();
    let manager: ZwlrVirtualPointerManagerV1 =
        globals.bind(&handle, 2..=2, ()).map_err(wayland_error)?;
    let outputs = globals.contents().with_list(|list| {
        list.iter()
            .filter(|global| global.interface == "wl_output" && global.version >= 4)
            .map(|global| {
                let output: wl_output::WlOutput =
                    globals.registry().bind(global.name, 4, &handle, global.name);
                (global.name, output)
            })
            .collect::<Vec<_>>()
    });
    let mut state = RegistryState::default();
    queue.roundtrip(&mut state).map_err(wayland_error)?;
    let (id, output) = outputs.iter().find(|(id, _)| {
        state.outputs.get(id).is_some_and(|info| info.name.as_deref() == Some(output_name))
    }).ok_or_else(|| Error::Input(format!("Wayland output '{output_name}' is unavailable")))?;
    if !state.outputs.get(id).is_some_and(|info| info.normal_transform) {
        return Err(Error::Input(format!(
            "auto-scroll requires an unrotated, unmirrored output ('{output_name}')"
        )));
    }

    let pointer = manager.create_virtual_pointer_with_output(None, Some(output), &handle, ());
    pointer.motion_absolute(0, x, y, width, height);
    pointer.frame();

    match action {
        Action::Scroll(direction) => {
            let steps = match direction {
                Direction::Up => -4,
                Direction::Down => 4,
            };
            pointer.axis_source(wl_pointer::AxisSource::Wheel);
            pointer.axis_discrete(
                0,
                wl_pointer::Axis::VerticalScroll,
                f64::from(steps) * 15.0,
                steps,
            );
            pointer.frame();
        }
        Action::Click => {
            const BTN_LEFT: u32 = 0x110;
            pointer.button(0, BTN_LEFT, wl_pointer::ButtonState::Pressed);
            pointer.frame();
            pointer.button(0, BTN_LEFT, wl_pointer::ButtonState::Released);
            pointer.frame();
        }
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
    Error::Input(format!("Wayland auto-scroll failed: {error}"))
}
