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
    color_management::v1::client::{
        wp_color_management_output_v1 as cmout, wp_color_management_surface_v1 as cmsurf,
        wp_color_manager_v1 as cm, wp_image_description_creator_params_v1 as cmcreator,
        wp_image_description_info_v1 as cminfo, wp_image_description_v1 as cmdesc,
    },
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

/// HDR transfer of the current/resulting source, when it is HDR at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HdrKind {
    Pq,
    Hlg,
}
impl HdrKind {
    fn idx(self) -> usize {
        match self {
            Self::Pq => 0,
            Self::Hlg => 1,
        }
    }
}

/// Userdata for image-description objects: ones we create parametrically are
/// tracked by kind; output descriptions are only mined for their info.
#[derive(Clone, Copy)]
enum DescUser {
    Make(HdrKind),
    Output,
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
    cm: Option<cm::WpColorManagerV1>,
    cm_pq: bool,
    cm_hlg: bool,
    cm_bt2020: bool,
    cm_set_luminances: bool,
    cm_intents: Vec<cm::RenderIntent>,
    cm_intent: Option<cm::RenderIntent>,
    cm_descs: [Option<cmdesc::WpImageDescriptionV1>; 2],
    cm_desc_ready: [bool; 2],
    cm_desc_created: bool,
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
    cm_surface: Option<cmsurf::WpColorManagementSurfaceV1>,
    cm_output: Option<cmout::WpColorManagementOutputV1>,
    cm_info: Option<cminfo::WpImageDescriptionInfoV1>,
    out_tf: Option<cm::TransferFunction>,
    out_target_max: Option<u32>,
    out_lum_max: Option<u32>,
    hdr_kind: Option<HdrKind>,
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
            cm: globals.bind(&qh, 1..=3, ()).ok(),
            cm_pq: false,
            cm_hlg: false,
            cm_bt2020: false,
            cm_set_luminances: false,
            cm_intents: Vec::new(),
            cm_intent: None,
            cm_descs: [None, None],
            cm_desc_ready: [false, false],
            cm_desc_created: false,
        };
        for global in globals.contents().clone_list() {
            if global.interface == "wl_output" {
                state.add(globals.registry(), global.name, global.version, &qh);
            }
        }
        queue.roundtrip(&mut state)?;
        if state.cm.is_some() {
            // Collect color-management supported sets/output descriptions.
            queue.roundtrip(&mut state)?;
        }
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
    /// Point the output surface's color description at `kind` (HDR
    /// passthrough), or clear it for SDR. Returns true only when the surface
    /// state now matches passthrough for `kind` and is safe to feed
    /// un-tonemapped HDR signal values. Never sends a request with a
    /// not-ready description or an unadvertised intent (fatal errors).
    pub fn surface_hdr(&mut self, id: u32, kind: Option<HdrKind>) -> bool {
        let ready = kind.is_some_and(|k| self.state.cm_desc_ready[k.idx()]);
        let intent = self.state.cm_intent;
        let desc = kind.and_then(|k| self.state.cm_descs[k.idx()].clone());
        let capable = self.state.hdr_capable(id);
        let Some(o) = self.state.find(id) else {
            return false;
        };
        match kind {
            None => {
                if o.hdr_kind.is_some() {
                    if let Some(s) = &o.cm_surface {
                        s.unset_image_description();
                    }
                    o.hdr_kind = None;
                }
                true
            }
            Some(k) => {
                if o.hdr_kind == Some(k) {
                    return true;
                }
                if o.hdr_kind.is_some() {
                    if let Some(s) = &o.cm_surface {
                        s.unset_image_description();
                    }
                    o.hdr_kind = None;
                }
                if ready
                    && capable
                    && let (Some(s), Some(d), Some(intent)) = (&o.cm_surface, &desc, intent)
                {
                    s.set_image_description(d, intent);
                    o.hdr_kind = Some(k);
                    return true;
                }
                false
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
    /// True when this output natively reports a PQ image description with a
    /// genuinely HDR peak (>= 400 cd/m²), so HDR passthrough is meaningful.
    fn hdr_capable(&self, id: u32) -> bool {
        if !(self.cm_pq && self.cm_bt2020) {
            return false;
        }
        self.outputs.iter().find(|o| o.id == id).is_some_and(|o| {
            o.out_tf == Some(cm::TransferFunction::St2084Pq)
                && o.out_target_max.or(o.out_lum_max).is_some_and(|m| m >= 400)
        })
    }

    pub fn cm_summary(&self) -> String {
        if self.cm.is_none() {
            return "color-manager: unavailable".into();
        }
        let yn = |b: bool| if b { "yes" } else { "no" };
        let outs: Vec<String> = self
            .outputs
            .iter()
            .map(|o| {
                format!(
                    "{}:{}",
                    o.name,
                    if self.hdr_capable(o.id) { "hdr" } else { "sdr" }
                )
            })
            .collect();
        format!(
            "color-manager: pq={} hlg={} bt2020={} descs-ready={}/{} outputs={}",
            yn(self.cm_pq),
            yn(self.cm_hlg),
            yn(self.cm_bt2020),
            self.cm_desc_ready.iter().filter(|b| **b).count(),
            2,
            outs.join(",")
        )
    }

    /// Create the PQ/HLG BT.2020 image descriptions once the compositor's
    /// supported sets are known. Only advertised tf/primaries are requested:
    /// invalid requests are fatal protocol errors.
    fn create_cm_descriptions(&mut self, qh: &QueueHandle<Self>) {
        if self.cm_desc_created {
            return;
        }
        self.cm_desc_created = true;
        let Some(cm) = self.cm.take() else { return };
        for (kind, tf, supported) in [
            (HdrKind::Pq, cm::TransferFunction::St2084Pq, self.cm_pq),
            (HdrKind::Hlg, cm::TransferFunction::Hlg, self.cm_hlg),
        ] {
            if !supported || !self.cm_bt2020 {
                continue;
            }
            let creator = cm.create_parametric_creator(qh, ());
            creator.set_tf_named(tf);
            creator.set_primaries_named(cm::Primaries::Bt2020);
            if self.cm_set_luminances {
                // min_lum is in 0.0001 cd/m² units; max/reference are cd/m².
                // With PQ the max is ignored (min + 10000 cd/m²).
                creator.set_luminances(0, 10000, 203);
            }
            let desc = creator.create(qh, DescUser::Make(kind));
            self.cm_descs[kind.idx()] = Some(desc);
        }
        self.cm = Some(cm);
    }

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
        let cm_surface = self.cm.as_ref().map(|c| c.get_surface(&surface, qh, ()));
        let cm_output = self.cm.as_ref().map(|c| c.get_output(&output, qh, id));
        let cm_info = cm_output.as_ref().map(|co| {
            let d = co.get_image_description(qh, DescUser::Output);
            let info = d.get_information(qh, id);
            d.destroy();
            info
        });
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
            cm_surface,
            cm_output,
            cm_info,
            out_tf: None,
            out_target_max: None,
            out_lum_max: None,
            hdr_kind: None,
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
        if let Some(s) = &self.cm_surface {
            s.destroy();
        }
        if let Some(o) = &self.cm_output {
            o.destroy();
        }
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

fn mode_size(width: i32, height: i32) -> (u32, u32) {
    (width.max(0) as u32, height.max(0) as u32)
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
            } if flags.contains(wl_output::Mode::Current) => o.mode = mode_size(width, height),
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
impl Dispatch<cm::WpColorManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &cm::WpColorManagerV1,
        event: cm::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use cm::{Event, Feature, Primaries, RenderIntent, TransferFunction};
        match event {
            Event::SupportedTfNamed {
                tf: WEnum::Value(tf),
            } => match tf {
                TransferFunction::St2084Pq => state.cm_pq = true,
                TransferFunction::Hlg => state.cm_hlg = true,
                _ => {}
            },
            Event::SupportedPrimariesNamed {
                primaries: WEnum::Value(Primaries::Bt2020),
            } => state.cm_bt2020 = true,
            Event::SupportedFeature {
                feature: WEnum::Value(Feature::SetLuminances),
            } => state.cm_set_luminances = true,
            Event::SupportedIntent {
                render_intent: WEnum::Value(i),
            } => state.cm_intents.push(i),
            Event::Done => {
                state.cm_intent = [
                    RenderIntent::Perceptual,
                    RenderIntent::Relative,
                    RenderIntent::Absolute,
                ]
                .iter()
                .find(|i| state.cm_intents.contains(i))
                .copied()
                .or_else(|| state.cm_intents.first().copied());
                state.create_cm_descriptions(qh);
            }
            _ => {}
        }
    }
}

impl Dispatch<cmdesc::WpImageDescriptionV1, DescUser> for State {
    fn event(
        state: &mut Self,
        _: &cmdesc::WpImageDescriptionV1,
        event: cmdesc::Event,
        user: &DescUser,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let DescUser::Make(kind) = user else { return };
        match event {
            cmdesc::Event::Ready { .. } | cmdesc::Event::Ready2 { .. } => {
                state.cm_desc_ready[kind.idx()] = true
            }
            cmdesc::Event::Failed { .. } => state.cm_desc_ready[kind.idx()] = false,
            _ => {}
        }
    }
}

impl Dispatch<cmout::WpColorManagementOutputV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &cmout::WpColorManagementOutputV1,
        event: cmout::Event,
        id: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if matches!(event, cmout::Event::ImageDescriptionChanged)
            && let Some(o) = state.find(*id)
        {
            o.cm_info = None;
            o.out_tf = None;
            o.out_target_max = None;
            o.out_lum_max = None;
            if let Some(co) = &o.cm_output {
                let d = co.get_image_description(qh, DescUser::Output);
                o.cm_info = Some(d.get_information(qh, *id));
                d.destroy();
            }
        }
    }
}

impl Dispatch<cminfo::WpImageDescriptionInfoV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &cminfo::WpImageDescriptionInfoV1,
        event: cminfo::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(o) = state.find(*id) else { return };
        match event {
            cminfo::Event::TfNamed {
                tf: WEnum::Value(tf),
            } => o.out_tf = Some(tf),
            cminfo::Event::TargetLuminance { max_lum, .. } => o.out_target_max = Some(max_lum),
            cminfo::Event::Luminances { max_lum, .. } => o.out_lum_max = Some(max_lum),
            _ => {}
        }
    }
}
delegate_noop!(State: ignore cmsurf::WpColorManagementSurfaceV1);
delegate_noop!(State: ignore cmcreator::WpImageDescriptionCreatorParamsV1);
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

#[test]
fn mode_clamps_negative_dimensions() {
    assert_eq!(mode_size(1920, 1080), (1920, 1080));
    assert_eq!(mode_size(-1, -100), (0, 0));
    assert_eq!(mode_size(0, 720), (0, 720));
}
