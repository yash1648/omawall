//! Native Wayland xdg-shell + wl_shm + wl_seat host for Omawall's portable `App`.

use super::{
    app::{App, GuiHost, HostEvent, Key},
    canvas::ShmBuffers,
    keys,
    thumb::ThumbLoader,
};
use anyhow::{Context, Result};
use std::{
    io::Read,
    os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
    path::PathBuf,
    time::Duration,
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_compositor::WlCompositor,
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{DndAction, WlDataDeviceManager},
        wl_data_offer::{self, WlDataOffer},
        wl_keyboard::{self, WlKeyboard},
        wl_pointer::{self, WlPointer},
        wl_registry,
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::{self, WlSurface},
    },
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

struct WaylandHost;

impl GuiHost for WaylandHost {
    fn fallback_monitors(&self) -> Vec<String> {
        crate::display::Display::connect()
            .map(|d| d.outputs.iter().map(|o| o.name.clone()).collect())
            .unwrap_or_default()
    }
}

struct WaylandApp {
    app: App,
    _compositor: WlCompositor,
    shm: WlShm,
    surface: WlSurface,
    _xdg_surface: XdgSurface,
    _toplevel: XdgToplevel,
    _seat: Option<WlSeat>,
    _data_device: Option<WlDataDevice>,
    dnd_offer: Option<WlDataOffer>,
    offer_has_uri: bool,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    buffers: Option<ShmBuffers>,
    configured: bool,
    pending_w: i32,
    pending_h: i32,
    mouse_x: i32,
    mouse_y: i32,
    shift: bool,
}

impl WaylandApp {
    fn present(&mut self, qh: &QueueHandle<Self>) -> Result<()> {
        if !self.configured || !self.app.is_dirty() {
            return Ok(());
        }
        let w = self.app.width();
        let h = self.app.height();
        if self
            .buffers
            .as_ref()
            .is_none_or(|b| b.width != w || b.height != h)
        {
            self.buffers = Some(ShmBuffers::create(&self.shm, qh, w, h)?);
        }
        self.app.render();
        let Some(buffers) = self.buffers.as_mut() else {
            return Ok(());
        };
        if let Some(buf) = buffers.write_and_pick(self.app.canvas()) {
            self.surface.attach(Some(buf), 0, 0);
            self.surface.damage_buffer(0, 0, w, h);
            self.surface.commit();
            self.app.clear_dirty();
        }
        Ok(())
    }
}

pub fn run() -> Result<()> {
    let conn = Connection::connect_to_env().context("cannot connect to Wayland display")?;
    let (globals, mut queue) = registry_queue_init::<WaylandApp>(&conn)?;
    let qh = queue.handle();

    let compositor: WlCompositor = globals.bind(&qh, 4..=6, ()).context("wl_compositor")?;
    let shm: WlShm = globals.bind(&qh, 1..=1, ()).context("wl_shm")?;
    let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).context("xdg_wm_base")?;
    let seat: Option<WlSeat> = globals.bind(&qh, 1..=9, ()).ok();
    let ddm: Option<WlDataDeviceManager> = globals.bind(&qh, 1..=3, ()).ok();
    let data_device = seat
        .as_ref()
        .zip(ddm.as_ref())
        .map(|(s, m)| m.get_data_device(s, &qh, ()));

    let surface = compositor.create_surface(&qh, ());
    let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg_surface.get_toplevel(&qh, ());
    toplevel.set_title("Omawall".into());
    toplevel.set_app_id("omawall".into());
    toplevel.set_min_size(820, 560);
    surface.commit();

    let loader = ThumbLoader::spawn()?;
    let mut state = WaylandApp {
        app: App::new(loader, &WaylandHost),
        _compositor: compositor,
        shm,
        surface,
        _xdg_surface: xdg_surface,
        _toplevel: toplevel,
        _seat: seat,
        _data_device: data_device,
        dnd_offer: None,
        offer_has_uri: false,
        pointer: None,
        keyboard: None,
        buffers: None,
        configured: false,
        pending_w: 1080,
        pending_h: 700,
        mouse_x: -1,
        mouse_y: -1,
        shift: false,
    };

    let _ = wm_base;

    while !state.app.should_quit() {
        state.app.drain_thumbs();
        queue.dispatch_pending(&mut state)?;
        state.present(&qh)?;
        conn.flush()?;

        if state.app.last_poll_elapsed() >= Duration::from_secs(2) {
            state.app.refresh_status(&WaylandHost);
            state.present(&qh)?;
            conn.flush()?;
        }

        if let Some(guard) = conn.prepare_read() {
            let mut fds = [
                libc::pollfd {
                    fd: guard.connection_fd().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: state.app.loader().wake_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: fds points to 2 valid pollfd entries; timeout 1000ms.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, 1000) };
            if n > 0 && fds[0].revents & libc::POLLIN != 0 {
                let _ = guard.read();
            } else {
                drop(guard);
            }
        }
    }
    Ok(())
}

fn translate_evdev_key(key: u32, shift: bool) -> Option<Key> {
    match key {
        1 => Some(Key::Escape),
        14 => Some(Key::Backspace),
        28 => Some(Key::Enter),
        103 => Some(Key::Up),
        104 => Some(Key::PageUp),
        108 => Some(Key::Down),
        109 => Some(Key::PageDown),
        _ => keys::evdev_to_char(key, shift).map(Key::Char),
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for WaylandApp {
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

impl Dispatch<WlCompositor, ()> for WaylandApp {
    fn event(
        _: &mut Self,
        _: &WlCompositor,
        _: wayland_client::protocol::wl_compositor::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlShm, ()> for WaylandApp {
    fn event(
        _: &mut Self,
        _: &WlShm,
        _: wl_shm::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlShmPool, ()> for WaylandApp {
    fn event(
        _: &mut Self,
        _: &WlShmPool,
        _: wayland_client::protocol::wl_shm_pool::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlBuffer, usize> for WaylandApp {
    fn event(
        state: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        idx: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event
            && let Some(b) = state.buffers.as_mut()
            && let Some(slot) = b.slots.get_mut(*idx)
        {
            slot.busy = false;
        }
    }
}

impl Dispatch<WlSurface, ()> for WaylandApp {
    fn event(
        _: &mut Self,
        _: &WlSurface,
        _: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Pointer) {
                if state.pointer.is_none() {
                    state.pointer = Some(seat.get_pointer(qh, ()));
                }
            } else if let Some(p) = state.pointer.take() {
                p.release();
            }
            if caps.contains(wl_seat::Capability::Keyboard) {
                if state.keyboard.is_none() {
                    state.keyboard = Some(seat.get_keyboard(qh, ()));
                }
            } else if let Some(k) = state.keyboard.take() {
                k.release();
            }
        }
    }
}

impl Dispatch<WlPointer, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            }
            | wl_pointer::Event::Enter {
                surface_x,
                surface_y,
                ..
            } => {
                state.mouse_x = surface_x as i32;
                state.mouse_y = surface_y as i32;
                state.app.handle_event(
                    HostEvent::PointerMove {
                        x: state.mouse_x,
                        y: state.mouse_y,
                    },
                    &WaylandHost,
                );
            }
            wl_pointer::Event::Leave { .. } => {
                state.mouse_x = -1;
                state.mouse_y = -1;
                state
                    .app
                    .handle_event(HostEvent::PointerLeave, &WaylandHost);
            }
            wl_pointer::Event::Button {
                button: 0x110,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } => {
                state.app.handle_event(
                    HostEvent::PointerDown {
                        x: state.mouse_x,
                        y: state.mouse_y,
                    },
                    &WaylandHost,
                );
            }
            wl_pointer::Event::Axis {
                axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
                value,
                ..
            } => {
                state.app.handle_event(
                    HostEvent::Scroll {
                        delta_y: (value * 3.0) as i32,
                    },
                    &WaylandHost,
                );
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                state.shift = (mods_depressed & 1) != 0;
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => {
                if key == 42 || key == 54 {
                    state.shift = true;
                    return;
                }
                if let Some(k) = translate_evdev_key(key, state.shift) {
                    state
                        .app
                        .handle_event(HostEvent::KeyDown { key: k }, &WaylandHost);
                }
            }
            wl_keyboard::Event::Key {
                key: 42 | 54,
                state: WEnum::Value(wl_keyboard::KeyState::Released),
                ..
            } => {
                state.shift = false;
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgWmBase, ()> for WaylandApp {
    fn event(
        _: &mut Self,
        wm: &XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        xdg: &XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg.ack_configure(serial);
            state.configured = true;
            state.app.handle_event(
                HostEvent::Resize {
                    width: state.pending_w.max(820),
                    height: state.pending_h.max(560),
                },
                &WaylandHost,
            );
        }
    }
}

impl Dispatch<XdgToplevel, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                if width > 0 {
                    state.pending_w = width;
                }
                if height > 0 {
                    state.pending_h = height;
                }
            }
            xdg_toplevel::Event::Close => {
                state
                    .app
                    .handle_event(HostEvent::CloseRequested, &WaylandHost);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataDeviceManager, ()> for WaylandApp {
    fn event(
        _: &mut Self,
        _: &WlDataDeviceManager,
        _: wayland_client::protocol::wl_data_device_manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlDataOffer, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event
            && mime_type == "text/uri-list"
        {
            state.offer_has_uri = true;
        }
    }
}

impl Dispatch<WlDataDevice, ()> for WaylandApp {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        conn: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { .. } => {
                state.offer_has_uri = false;
            }
            wl_data_device::Event::Enter { serial, id, .. } => {
                state.dnd_offer = id;
                if let Some(offer) = &state.dnd_offer
                    && state.offer_has_uri
                {
                    offer.accept(serial, Some("text/uri-list".into()));
                    offer.set_actions(DndAction::Copy, DndAction::Copy);
                }
            }
            wl_data_device::Event::Motion { time, .. } => {
                if let Some(offer) = &state.dnd_offer
                    && state.offer_has_uri
                {
                    offer.accept(time, Some("text/uri-list".into()));
                }
            }
            wl_data_device::Event::Leave => {
                state.dnd_offer = None;
                state.offer_has_uri = false;
            }
            wl_data_device::Event::Drop => {
                if let Some(offer) = state.dnd_offer.take()
                    && state.offer_has_uri
                {
                    let mut fds = [0i32; 2];
                    // SAFETY: pipe creates two valid file descriptors on success.
                    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } == 0 {
                        // SAFETY: fds[0] and fds[1] are newly opened descriptors.
                        let (mut reader, writer) = unsafe {
                            (
                                std::fs::File::from_raw_fd(fds[0]),
                                OwnedFd::from_raw_fd(fds[1]),
                            )
                        };
                        offer.receive("text/uri-list".into(), writer.as_fd());
                        let _ = conn.flush();
                        drop(writer);
                        let mut buf = Vec::new();
                        let _ = (&mut reader).take(16 * 1024).read_to_end(&mut buf);
                        if let Some(path) = parse_uri_list(&String::from_utf8_lossy(&buf)) {
                            state
                                .app
                                .handle_event(HostEvent::DropFile { path }, &WaylandHost);
                        }
                    }
                    offer.finish();
                    offer.destroy();
                }
                state.offer_has_uri = false;
            }
            _ => {}
        }
    }
}

fn parse_uri_list(text: &str) -> Option<PathBuf> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(raw) = line.strip_prefix("file://") {
            let path_part = raw.strip_prefix("localhost").unwrap_or(raw);
            if path_part.starts_with('/') {
                return Some(PathBuf::from(percent_decode(path_part)));
            }
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_list_parses_and_decodes_spaces() {
        let list = "# comment\r\nfile:///home/user/My%20Video.mp4\r\n";
        assert_eq!(
            parse_uri_list(list),
            Some(PathBuf::from("/home/user/My Video.mp4"))
        );
    }
}
