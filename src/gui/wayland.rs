//! Native Wayland xdg-shell + wl_shm + wl_seat host for Omawall's portable `App`.

use super::{
    app::{App, GuiHost, HostEvent, Key},
    canvas::ShmBuffers,
    keys,
    thumb::ThumbLoader,
};
use anyhow::{Context, Result};
use std::{os::fd::AsRawFd, time::Duration};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_compositor::WlCompositor,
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
