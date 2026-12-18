//! Background surfaces. The renderer owns EGL windows and commits via swap.
use std::{ffi::c_void, io::ErrorKind, ops::Deref, os::fd::AsRawFd};

use anyhow::{Context, Result};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    backend::WaylandError,
    delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_callback, wl_compositor, wl_output, wl_region, wl_registry, wl_surface},
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1, wp_fractional_scale_v1 as fractional,
    },
    presentation_time::client::{wp_presentation, wp_presentation_feedback as feedback},
    viewporter::client::{wp_viewport, wp_viewporter},
};
use wayland_protocols_wlr::{
    layer_shell::v1::client::{zwlr_layer_shell_v1 as shell, zwlr_layer_surface_v1 as layer},
    output_power_management::v1::client::{
        zwlr_output_power_manager_v1, zwlr_output_power_v1 as power,
    },
};

pub struct Display {
    state: State,
    queue: EventQueue<State>,
    connection: Connection,
}

impl Deref for Display {
    type Target = State;
    fn deref(&self) -> &State {
        &self.state
    }
}

pub struct State {
    pub outputs: Vec<Output>,
    // Give the caller one iteration to release EGL windows before wl_surface.destroy.
    retired: Vec<Output>,
    compositor: wl_compositor::WlCompositor,
    shell: shell::ZwlrLayerShellV1,
    viewporter: Option<wp_viewporter::WpViewporter>,
    fractional: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    power: Option<zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1>,
    presentation: Option<wp_presentation::WpPresentation>,
}

pub struct Output {
    pub id: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub powered: bool,
    pub ready: bool,
    pub timings: Option<Timings>,
    pub surface: wl_surface::WlSurface,
    output: wl_output::WlOutput,
    layer: layer::ZwlrLayerSurfaceV1,
    viewport: Option<wp_viewport::WpViewport>,
    fractional: Option<fractional::WpFractionalScaleV1>,
    power: Option<power::ZwlrOutputPowerV1>,
    logical: Option<(u32, u32)>,
    mode: (u32, u32),
    rotated: bool,
    integer_scale: u32,
    preferred: Option<u32>,
}

#[derive(Default)]
pub struct Timings {
    outstanding: u8,
    pub presented: u64,
    pub discarded: u64,
    last_ns: Option<u64>,
    pub interval_us: u64,
}

impl Display {
    pub fn connect() -> Result<Self> {
        let connection = Connection::connect_to_env().context("connecting to Wayland")?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let qh = queue.handle();
        let mut state = State {
            outputs: Vec::new(),
            retired: Vec::new(),
            compositor: globals.bind(&qh, 3..=4, ()).context("wl_compositor v3")?,
            shell: globals.bind(&qh, 1..=4, ()).context("wlr-layer-shell")?,
            viewporter: globals.bind(&qh, 1..=1, ()).ok(),
            fractional: globals.bind(&qh, 1..=1, ()).ok(),
            power: globals.bind(&qh, 1..=1, ()).ok(),
            presentation: globals.bind(&qh, 1..=1, ()).ok(),
        };
        for global in globals.contents().clone_list() {
            if global.interface == "wl_output" {
                state.add(globals.registry(), global.name, global.version, &qh);
            }
        }
        queue.roundtrip(&mut state)?;
        let display = Self {
            state,
            queue,
            connection,
        };
        display.flush()?;
        Ok(display)
    }

    pub fn raw(&self) -> *mut c_void {
        self.connection.backend().display_ptr().cast()
    }

    pub fn fd(&self) -> i32 {
        self.connection.backend().poll_fd().as_raw_fd()
    }

    pub fn dispatch(&mut self) -> Result<()> {
        self.state.retired.clear();
        self.queue.dispatch_pending(&mut self.state)?;
        if let Some(read) = self.connection.prepare_read() {
            nonblocking(read.read())?;
        }
        self.queue.dispatch_pending(&mut self.state)?;
        self.flush()
    }

    pub fn flush(&self) -> Result<()> {
        nonblocking(self.connection.flush())
    }

    pub fn request_frame(&mut self, id: u32) {
        if let Some(output) = self
            .state
            .outputs
            .iter_mut()
            .find(|o| o.id == id && o.ready)
        {
            output.ready = false;
            output.surface.frame(&self.queue.handle(), id);
            if let (Some(p), Some(t)) = (&self.state.presentation, &mut output.timings)
                && t.outstanding < 4
            {
                p.feedback(&output.surface, &self.queue.handle(), id);
                t.outstanding += 1;
            }
        }
    }
    pub fn unmap(&mut self, id: u32) {
        if let Some(o) = self.state.find(id) {
            o.surface.attach(None, 0, 0);
            o.surface.commit();
            o.logical = None;
            o.width = 0;
            o.height = 0;
            o.ready = true;
            anchor(&o.layer);
            o.surface.commit();
        }
    }
}

fn anchor(layer: &layer::ZwlrLayerSurfaceV1) {
    use layer::Anchor;
    layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
    layer.set_size(0, 0);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(layer::KeyboardInteractivity::None);
}

fn nonblocking<T>(result: Result<T, WaylandError>) -> Result<()> {
    match result {
        Ok(_) => Ok(()),
        Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => Ok(()),
        Err(e) => Err(e.into()),
    }
}

impl State {
    fn find(&mut self, id: u32) -> Option<&mut Output> {
        self.outputs.iter_mut().find(|o| o.id == id)
    }

    fn remove(&mut self, id: u32) {
        if let Some(i) = self.outputs.iter().position(|o| o.id == id) {
            self.retired.push(self.outputs.remove(i));
        }
    }

    fn add(
        &mut self,
        registry: &wl_registry::WlRegistry,
        id: u32,
        version: u32,
        qh: &QueueHandle<Self>,
    ) {
        let output = registry.bind(id, version.min(4), qh, id);
        let surface = self.compositor.create_surface(qh, ());
        let region = self.compositor.create_region(qh, ());
        surface.set_input_region(Some(&region));
        region.destroy();
        let layer = self.shell.get_layer_surface(
            &surface,
            Some(&output),
            shell::Layer::Background,
            "omawall".into(),
            qh,
            id,
        );
        anchor(&layer);
        let viewport = self
            .viewporter
            .as_ref()
            .map(|v| v.get_viewport(&surface, qh, ()));
        let fractional = viewport
            .as_ref()
            .and(self.fractional.as_ref())
            .map(|f| f.get_fractional_scale(&surface, qh, id));
        let power = self
            .power
            .as_ref()
            .map(|p| p.get_output_power(&output, qh, id));
        surface.commit();
        self.outputs.push(Output {
            id,
            name: format!("output-{id}"),
            width: 0,
            height: 0,
            powered: true,
            ready: true,
            timings: self.presentation.as_ref().map(|_| Timings::default()),
            surface,
            output,
            layer,
            viewport,
            fractional,
            power,
            logical: None,
            mode: (0, 0),
            rotated: false,
            integer_scale: 1,
            preferred: None,
        });
    }
}

fn pixels(logical: u32, scale: u32, mode: u32) -> u32 {
    // The background spans the entire mode. Preferred scale can lag configure.
    if mode != 0 {
        mode
    } else {
        ((u64::from(logical) * u64::from(scale) + 60) / 120) as u32
    }
}

impl Output {
    fn resize(&mut self) {
        let Some((w, h)) = self.logical else { return };
        let (mw, mh) = if self.rotated {
            (self.mode.1, self.mode.0)
        } else {
            self.mode
        };
        let scale = self.preferred.unwrap_or(self.integer_scale * 120);
        let size = |n, mode| {
            if self.viewport.is_some() || n == 0 {
                pixels(n, scale, mode)
            } else {
                n * self.integer_scale
            }
        };
        self.width = size(w, mw);
        self.height = size(h, mh);
        if self.width == 0 || self.height == 0 {
            self.width = 0;
            self.height = 0;
        } else if let Some(v) = &self.viewport {
            let logical = |n: u32, physical: u32| {
                if n != 0 {
                    n
                } else {
                    ((u64::from(physical) * 120 + u64::from(scale / 2)) / u64::from(scale)) as u32
                }
            };
            v.set_destination(
                logical(w, self.width) as i32,
                logical(h, self.height) as i32,
            );
        } else {
            self.surface.set_buffer_scale(self.integer_scale as i32);
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if let Some(p) = &self.power {
            p.destroy();
        }
        if let Some(f) = &self.fractional {
            f.destroy();
        }
        if let Some(v) = &self.viewport {
            v.destroy();
        }
        self.layer.destroy();
        self.surface.destroy();
        if self.output.version() >= 3 {
            self.output.release();
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == "wl_output" => state.add(registry, name, version, qh),
            wl_registry::Event::GlobalRemove { name } => state.remove(name),
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(o) = state.find(*id) else { return };
        use wl_output::Transform as T;
        match event {
            wl_output::Event::Name { name } => o.name = name,
            wl_output::Event::Geometry {
                transform: WEnum::Value(t),
                ..
            } => o.rotated = matches!(t, T::_90 | T::_270 | T::Flipped90 | T::Flipped270),
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => o.mode = (width as u32, height as u32),
            wl_output::Event::Scale { factor } => o.integer_scale = factor.max(1) as u32,
            wl_output::Event::Done => o.resize(),
            _ => {}
        }
    }
}

impl Dispatch<layer::ZwlrLayerSurfaceV1, u32> for State {
    fn event(
        state: &mut Self,
        surface: &layer::ZwlrLayerSurfaceV1,
        event: layer::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            layer::Event::Configure {
                serial,
                width,
                height,
            } => {
                if let Some(o) = state.find(*id) {
                    surface.ack_configure(serial);
                    o.logical = Some((width, height));
                    o.resize();
                }
            }
            layer::Event::Closed => state.remove(*id),
            _ => {}
        }
    }
}

impl Dispatch<fractional::WpFractionalScaleV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &fractional::WpFractionalScaleV1,
        event: fractional::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (Some(o), fractional::Event::PreferredScale { scale }) = (state.find(*id), event) {
            o.preferred = Some(scale.max(1));
            o.resize();
        }
    }
}

impl Dispatch<power::ZwlrOutputPowerV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &power::ZwlrOutputPowerV1,
        event: power::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(o) = state.find(*id) else { return };
        match event {
            power::Event::Mode { mode } => o.powered = mode != WEnum::Value(power::Mode::Off),
            power::Event::Failed => {
                if let Some(p) = o.power.take() {
                    p.destroy();
                }
                o.powered = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, u32> for State {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(o) = state.find(*id) {
            o.ready = true;
        }
    }
}

impl Dispatch<feedback::WpPresentationFeedback, u32> for State {
    fn event(
        state: &mut Self,
        _: &feedback::WpPresentationFeedback,
        event: feedback::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(t) = state.find(*id).and_then(|o| o.timings.as_mut()) else {
            return;
        };
        match event {
            feedback::Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                ..
            } => {
                let seconds = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
                let ns = seconds
                    .saturating_mul(1_000_000_000)
                    .saturating_add(tv_nsec.into());
                if let Some(last) = t.last_ns.replace(ns) {
                    t.interval_us = ns.saturating_sub(last) / 1000
                }
                t.presented += 1;
            }
            feedback::Event::Discarded => t.discarded += 1,
            _ => return,
        }
        t.outstanding = t.outstanding.saturating_sub(1);
    }
}
delegate_noop!(State: ignore wp_presentation::WpPresentation);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore shell::ZwlrLayerShellV1);
delegate_noop!(State: ignore wp_viewporter::WpViewporter);
delegate_noop!(State: ignore wp_viewport::WpViewport);
delegate_noop!(State: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(State: ignore zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1);

#[test]
fn scaled_sizes_preserve_native_edges() {
    assert_eq!(pixels(1024, 120, 1280), 1280);
    assert_eq!(pixels(1536, 150, 1920), 1920);
    assert_eq!(pixels(1706, 180, 2560), 2560);
    assert_eq!(pixels(721, 180, 0), 1082);
    assert_eq!(pixels(0, 120, 1080), 1080);
}
