//! Wayland layer-shell presenter for the Linux HUD host: one click-through overlay surface per
//! HUD window, placed in compositor (layout) coordinates on the monitor that holds it.
//!
//! shortcut: screen positions are assumed to equal Wayland layout coordinates, which holds for
//! XWayland monitors at non-negative positions with scale 1; map through XWayland's output
//! layout if HUDs show up shifted on other setups.
//! shortcut: the surface is always click-through, so dragging HUDs in edit mode does not work on
//! Linux yet; give it an input region and pointer handling when that is needed.

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, Region};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{wl_output, wl_shm, wl_surface};
use smithay_client_toolkit::reexports::client::{Connection, EventQueue, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_registry, registry_handlers};

/// One frame to show: premultiplied RGBA rows, top-left screen position and global alpha.
pub(crate) struct FrameRef<'a> {
    pub width: i32,
    pub height: i32,
    pub pm_rgba: &'a [u8],
    pub position: (i32, i32),
    pub alpha: u8,
}

struct Placed {
    layer: LayerSurface,
    output: wl_output::WlOutput,
    size: (i32, i32),
    margin: (i32, i32),
    // Kept alive until replaced so the compositor can finish reading it.
    _buffer: Option<Buffer>,
}

struct State {
    registry: RegistryState,
    outputs: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    pool: SlotPool,
    placed: Option<Placed>,
    configured: bool,
}

pub(crate) struct Presenter {
    conn: Connection,
    queue: EventQueue<State>,
    qh: QueueHandle<State>,
    state: State,
    namespace: String,
}

impl Presenter {
    /// `None` without a Wayland session or layer-shell support; the host then keeps frames in memory.
    pub fn connect(namespace: &str) -> Option<Self> {
        let conn = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
        let qh = queue.handle();
        let shm = Shm::bind(&globals, &qh).ok()?;
        let mut state = State {
            registry: RegistryState::new(&globals),
            outputs: OutputState::new(&globals, &qh),
            compositor: CompositorState::bind(&globals, &qh).ok()?,
            layer_shell: LayerShell::bind(&globals, &qh).ok()?,
            pool: SlotPool::new(256 * 256 * 4, &shm).ok()?,
            shm,
            placed: None,
            configured: false,
        };
        // Learn the monitors' layout before the first frame is placed.
        queue.roundtrip(&mut state).ok()?;
        Some(Self { conn, queue, qh, state, namespace: namespace.to_owned() })
    }

    /// Handles events that already arrived (configures, buffer releases) without blocking.
    pub fn dispatch(&mut self) {
        let _ = self.conn.flush();
        if let Some(guard) = self.queue.prepare_read() {
            let _ = guard.read();
        }
        let _ = self.queue.dispatch_pending(&mut self.state);
    }

    pub fn hide(&mut self) {
        if self.state.placed.take().is_some() {
            self.state.configured = false;
            let _ = self.conn.flush();
        }
    }

    /// Shows `frame`; a frame outside every monitor (tests park HUDs offscreen) is hidden instead.
    pub fn show(&mut self, frame: &FrameRef<'_>) {
        self.dispatch();
        let Some((output, origin)) = self.output_at(frame.position) else {
            self.hide();
            return;
        };
        let size = (frame.width, frame.height);
        let margin = (frame.position.0 - origin.0, frame.position.1 - origin.1);
        if self.state.placed.as_ref().is_some_and(|p| p.output != output) {
            self.hide();
        }
        if self.state.placed.is_none() && !self.create_surface(&output, size, margin) {
            return;
        }
        let Some(placed) = self.state.placed.as_mut() else { return };
        if placed.size != size {
            placed.layer.set_size(size.0 as u32, size.1 as u32);
            placed.size = size;
        }
        if placed.margin != margin {
            placed.layer.set_margin(margin.1, 0, 0, margin.0);
            placed.margin = margin;
        }
        let stride = frame.width * 4;
        let Ok((buffer, canvas)) =
            self.state.pool.create_buffer(frame.width, frame.height, stride, wl_shm::Format::Argb8888)
        else {
            return;
        };
        write_argb8888(frame.pm_rgba, frame.alpha, canvas);
        let surface = placed.layer.wl_surface();
        if buffer.attach_to(surface).is_err() {
            return;
        }
        surface.damage_buffer(0, 0, frame.width, frame.height);
        placed.layer.commit();
        placed._buffer = Some(buffer);
        let _ = self.conn.flush();
    }

    fn create_surface(&mut self, output: &wl_output::WlOutput, size: (i32, i32), margin: (i32, i32)) -> bool {
        let surface = self.state.compositor.create_surface(&self.qh);
        let layer = self.state.layer_shell.create_layer_surface(
            &self.qh,
            surface,
            Layer::Overlay,
            Some(self.namespace.clone()),
            Some(output),
        );
        layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        // -1: position from the monitor edge, ignoring bars' exclusive zones.
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(size.0 as u32, size.1 as u32);
        layer.set_margin(margin.1, 0, 0, margin.0);
        // An empty input region makes the overlay click-through.
        if let Ok(region) = Region::new(&self.state.compositor) {
            layer.set_input_region(Some(region.wl_region()));
        }
        layer.commit();
        self.state.configured = false;
        self.state.placed = Some(Placed { layer, output: output.clone(), size, margin, _buffer: None });
        // The first buffer may only be attached after the compositor's first configure.
        while !self.state.configured {
            if self.queue.blocking_dispatch(&mut self.state).is_err() || self.state.placed.is_none() {
                self.state.placed = None;
                return false;
            }
        }
        true
    }

    /// The monitor whose layout rect contains `point`, and that monitor's top-left corner.
    /// The output showing `point` and its origin. Frame positions are XWayland coordinates
    /// (from the game window), so the XWayland monitor under the point is matched to the Wayland
    /// output of the same name; the compositor's own layout can differ (rotated or negative
    /// positions). Without XWayland monitors, falls back to Wayland positions.
    fn output_at(&self, point: (i32, i32)) -> Option<(wl_output::WlOutput, (i32, i32))> {
        let x_monitors = gh_win32::capture::monitors();
        if !x_monitors.is_empty() {
            let m = x_monitors.iter().find(|m| {
                let (l, t, r, b) = m.bounds;
                rect_contains((l, t, r - l, b - t), point)
            })?;
            let named = self.state.outputs.outputs().find(|o| {
                self.state.outputs.info(o).and_then(|i| i.name).as_deref() == Some(m.name.as_str())
            });
            // Compositors without wl_output names fall through to the position match below.
            if let Some(output) = named {
                return Some((output, (m.bounds.0, m.bounds.1)));
            }
        }
        self.state.outputs.outputs().find_map(|output| {
            let info = self.state.outputs.info(&output)?;
            let (x, y) = info.logical_position.unwrap_or(info.location);
            let (w, h) = info.logical_size.or_else(|| {
                info.modes.iter().find(|m| m.current).map(|m| m.dimensions)
            })?;
            rect_contains((x, y, w, h), point).then_some((output, (x, y)))
        })
    }
}

fn rect_contains((x, y, w, h): (i32, i32, i32, i32), (px, py): (i32, i32)) -> bool {
    px >= x && py >= y && px < x + w && py < y + h
}

/// Premultiplied RGBA -> Wayland ARGB8888 (premultiplied, little-endian B,G,R,A), scaled by `alpha`.
fn write_argb8888(pm_rgba: &[u8], alpha: u8, out: &mut [u8]) {
    let (src, dst) = (pm_rgba.as_chunks::<4>().0, out.as_chunks_mut::<4>().0);
    if alpha == 255 {
        for (s, d) in src.iter().zip(dst) {
            *d = [s[2], s[1], s[0], s[3]];
        }
    } else {
        let a = u16::from(alpha);
        let mul = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
        for (s, d) in src.iter().zip(dst) {
            *d = [mul(s[2]), mul(s[1]), mul(s[0]), mul(s[3])];
        }
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        if self.placed.as_ref().is_some_and(|p| p.output == output) {
            self.placed = None;
        }
    }
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        // The compositor removed the surface (e.g. its monitor went away); recreate on next frame.
        self.placed = None;
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        _: LayerSurfaceConfigure,
        _: u32,
    ) {
        // sctk acks the configure; the size is ours (set_size), so nothing else to apply.
        self.configured = true;
    }
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(State);

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

smithay_client_toolkit::delegate_dispatch2!(State);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_premultiplied_rgba_to_argb8888_with_global_alpha() {
        let src = [10, 20, 30, 255, 0, 0, 0, 0];
        let mut out = [0u8; 8];
        write_argb8888(&src, 255, &mut out);
        assert_eq!(out, [30, 20, 10, 255, 0, 0, 0, 0]);
        write_argb8888(&src, 128, &mut out);
        assert_eq!(out, [15, 10, 5, 128, 0, 0, 0, 0]);
    }

    #[test]
    fn offscreen_test_position_is_on_no_monitor() {
        let monitor = (0, 0, 1920, 1080);
        assert!(rect_contains(monitor, (0, 0)));
        assert!(rect_contains(monitor, (1919, 1079)));
        assert!(!rect_contains(monitor, (1920, 0)));
        assert!(!rect_contains(monitor, crate::layered::OFFSCREEN_TEST_OFFSET));
    }
}
