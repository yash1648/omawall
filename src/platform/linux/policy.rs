//! Optional event sources for the main POLLIN loop. Lost sources fail open.
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct Policy {
    hypr: Option<Hypr>,
    x11: Option<super::x11::X11Policy>,
    power: Option<File>,
    sleep: Option<logind::Bus>,
    battery: bool,
}

impl Policy {
    pub fn take_layers_changed(&mut self) -> bool {
        self.hypr
            .as_mut()
            .is_some_and(|h| std::mem::take(&mut h.layers_dirty))
    }
    pub fn background_owner(&self) -> io::Result<Option<String>> {
        if super::is_x11() {
            return Ok(None);
        }
        let Some(h) = &self.hypr else {
            if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
                return Err(io::Error::other("Hyprland IPC unavailable"));
            }
            return Ok(None);
        };
        let layers: Value = h.snapshot(b"j/layers")?;
        let outputs = layers.as_object().ok_or(io::ErrorKind::InvalidData)?;
        let mut shell = false;
        for monitor in outputs.values() {
            if let Some(list) = monitor["levels"]["0"].as_array() {
                for layer in list {
                    match layer["namespace"].as_str() {
                        Some("omawall") if layer["pid"] == std::process::id() => (),
                        Some("omarchy-background") => shell = true,
                        other => return Ok(Some(other.unwrap_or("unknown").into())),
                    }
                }
            }
        }
        Ok(shell.then(|| "omarchy-background".into()))
    }
    pub fn new() -> Self {
        let power = power_events().ok();
        let x11_session = super::is_x11();
        Self {
            hypr: if x11_session { None } else { Hypr::connect() },
            x11: if x11_session {
                super::x11::X11Policy::connect()
            } else {
                None
            },
            battery: power.is_some() && discharging(),
            power,
            sleep: logind::Bus::connect(),
        }
    }

    pub fn fds(&self) -> impl Iterator<Item = i32> {
        [
            self.hypr.as_ref().map(|h| h.events.as_raw_fd()),
            self.x11.as_ref().map(super::x11::X11Policy::fd),
            self.power.as_ref().map(AsRawFd::as_raw_fd),
            self.sleep.as_ref().map(|s| s.fd),
        ]
        .into_iter()
        .flatten()
    }

    pub fn dispatch(&mut self, fd: i32) {
        if let Some(h) = &mut self.hypr
            && h.events.as_raw_fd() == fd
            && h.dispatch().is_err()
        {
            self.hypr = None;
        }
        if let Some(x) = &mut self.x11
            && x.fd() == fd
            && x.dispatch().is_err()
        {
            self.x11 = None;
        }
        if let Some(p) = &mut self.power
            && p.as_raw_fd() == fd
        {
            match power_changed(p) {
                Ok(true) => self.battery = discharging(),
                Ok(false) => (),
                Err(_) => {
                    self.power = None;
                    self.battery = false;
                }
            }
        }
        if let Some(s) = &self.sleep
            && s.fd == fd
            && !s.drain()
        {
            self.sleep = None;
        }
    }

    pub fn covered(&self, name: &str) -> bool {
        self.hypr.as_ref().is_some_and(|h| h.covered.contains(name))
            || self.x11.as_ref().is_some_and(|x| x.covered(name))
    }

    pub fn on_battery(&self) -> bool {
        self.battery
    }

    pub fn suspended(&self) -> bool {
        self.sleep.as_ref().is_some_and(|s| s.sleeping.get())
    }
}

struct Hypr {
    events: UnixStream,
    control: PathBuf,
    partial: Vec<u8>,
    covered: HashSet<String>,
    layers_dirty: bool,
}

impl Hypr {
    fn connect() -> Option<Self> {
        let root = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?)
            .join("hypr")
            .join(std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?);
        let events = UnixStream::connect(root.join(".socket2.sock")).ok()?;
        events.set_nonblocking(true).ok()?;
        let mut h = Self {
            events,
            control: root.join(".socket.sock"),
            partial: Vec::new(),
            covered: HashSet::new(),
            layers_dirty: false,
        };
        h.refresh();
        Some(h)
    }

    fn snapshot<T: serde::de::DeserializeOwned>(&self, command: &[u8]) -> io::Result<T> {
        let mut stream = UnixStream::connect(&self.control)?;
        let timeout = Some(Duration::from_millis(200));
        stream.set_read_timeout(timeout)?;
        stream.set_write_timeout(timeout)?;
        stream.write_all(command)?;
        let mut bytes = Vec::new();
        stream.take(16 << 20).read_to_end(&mut bytes)?;
        Ok(serde_json::from_slice(&bytes)?)
    }
    fn refresh(&mut self) {
        self.covered = match (
            self.snapshot::<Vec<Value>>(b"j/monitors"),
            self.snapshot::<Vec<Value>>(b"j/clients"),
        ) {
            (Ok(monitors), Ok(clients)) => fullscreen(&monitors, &clients),
            _ => HashSet::new(),
        };
    }

    fn dispatch(&mut self) -> io::Result<()> {
        // Socket2 can split a line or send several duplicate events in one read.
        let mut buf = [0; 8192];
        let mut dirty = false;
        loop {
            match self.events.read(&mut buf) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => {
                    self.partial.extend_from_slice(&buf[..n]);
                    if let Some(end) = self.partial.iter().rposition(|&b| b == b'\n') {
                        let lines = &self.partial[..end];
                        dirty |= lines.split(|&b| b == b'\n').any(relevant);
                        self.layers_dirty |= lines.split(|&b| b == b'\n').any(is_layer_event);
                        self.partial.drain(..=end);
                    }
                    if self.partial.len() > 65536 {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        if dirty {
            self.refresh();
        }
        Ok(())
    }
}

fn is_layer_event(line: &[u8]) -> bool {
    matches!(
        line.split(|&b| b == b'>').next().unwrap_or_default(),
        b"openlayer" | b"closelayer"
    )
}

fn relevant(line: &[u8]) -> bool {
    matches!(
        line.split(|&b| b == b'>').next().unwrap_or_default(),
        b"fullscreen"
            | b"workspace"
            | b"workspacev2"
            | b"moveworkspace"
            | b"moveworkspacev2"
            | b"activespecial"
            | b"activespecialv2"
            | b"monitoradded"
            | b"monitoraddedv2"
            | b"monitorremoved"
            | b"monitorremovedv2"
            | b"openwindow"
            | b"closewindow"
            | b"movewindow"
            | b"movewindowv2"
            | b"configreloaded"
    )
}

fn fullscreen(monitors: &[Value], clients: &[Value]) -> HashSet<String> {
    monitors
        .iter()
        .filter_map(|m| {
            let id = m["id"].as_i64()?;
            let active = m["activeWorkspace"]["id"].as_i64()?;
            let special = m["specialWorkspace"]["id"].as_i64().filter(|&i| i != 0);
            let covered = clients.iter().any(|c| {
                let workspace = c["workspace"]["id"].as_i64();
                // Internal fullscreen bit, not maximized (1) or client-requested state.
                c["fullscreen"].as_u64().is_some_and(|mode| mode & 2 != 0)
                    && c["mapped"] == true
                    && c["hidden"] == false
                    && c["monitor"] == id
                    && (workspace == Some(active) || (special.is_some() && workspace == special))
            });
            covered.then_some(m["name"].as_str()?.to_owned())
        })
        .collect()
}

fn power_events() -> io::Result<File> {
    // SAFETY: socket returns a fresh descriptor or a negative error.
    let fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            libc::NETLINK_KOBJECT_UEVENT,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: transfer sole ownership of the successful socket to File.
    let file = unsafe { File::from_raw_fd(fd) };
    // SAFETY: sockaddr_nl has only integer fields; zero requests an assigned port.
    let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    addr.nl_family = libc::AF_NETLINK as _;
    addr.nl_groups = 1;
    // SAFETY: addr lives through bind and its size matches the supplied pointer.
    if unsafe { libc::bind(fd, (&raw const addr).cast(), size_of_val(&addr) as _) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

fn power_changed(file: &mut File) -> io::Result<bool> {
    let mut buf = [0; 8192];
    let mut changed = false;
    loop {
        match file.read(&mut buf) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                changed |= buf[..n]
                    .split(|&b| b == 0)
                    .any(|s| s == b"SUBSYSTEM=power_supply")
            }
            Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => changed = true,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(changed),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

fn discharging() -> bool {
    let attr = |p: &Path, key: &str| fs::read_to_string(p.join(key)).unwrap_or_default();
    fs::read_dir("/sys/class/power_supply")
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let p = entry.path();
            attr(&p, "type").trim() == "Battery"
                && attr(&p, "scope").trim() != "Device"
                && attr(&p, "status").trim() == "Discharging"
        })
}

mod logind {
    use std::cell::Cell;
    use std::ffi::{c_char, c_void};
    use std::ptr::null_mut;
    use std::rc::Rc;

    type Ptr = *mut c_void;
    #[link(name = "systemd")]
    unsafe extern "C" {
        fn sd_bus_open_system(bus: *mut Ptr) -> i32;
        fn sd_bus_get_fd(bus: Ptr) -> i32;
        fn sd_bus_match_signal(
            bus: Ptr,
            slot: *mut Ptr,
            sender: *const c_char,
            path: *const c_char,
            interface: *const c_char,
            member: *const c_char,
            callback: unsafe extern "C" fn(Ptr, Ptr, Ptr) -> i32,
            data: Ptr,
        ) -> i32;
        fn sd_bus_message_read_basic(message: Ptr, kind: c_char, out: Ptr) -> i32;
        fn sd_bus_process(bus: Ptr, message: *mut Ptr) -> i32;
        fn sd_bus_unref(bus: Ptr) -> Ptr;
    }

    unsafe extern "C" fn prepare(message: Ptr, data: Ptr, _: Ptr) -> i32 {
        let mut flag = 0_i32;
        // SAFETY: sd-bus passes a live message; D-Bus booleans decode into C int.
        if unsafe { sd_bus_message_read_basic(message, b'b' as _, (&raw mut flag).cast()) } > 0 {
            // SAFETY: the bus owns a stable Rc allocation until after unref.
            unsafe { &*data.cast::<Cell<bool>>() }.set(flag != 0);
        }
        0
    }

    pub(super) struct Bus {
        raw: Ptr,
        pub(super) fd: i32,
        pub(super) sleeping: Rc<Cell<bool>>,
    }

    impl Bus {
        pub(super) fn connect() -> Option<Self> {
            let mut raw = null_mut();
            // SAFETY: valid output pointer; on success Bus takes the reference.
            if unsafe { sd_bus_open_system(&mut raw) } < 0 {
                return None;
            }
            // SAFETY: raw is live; fd is borrowed, not independently closed.
            let fd = unsafe { sd_bus_get_fd(raw) };
            let bus = Self {
                raw,
                fd,
                sleeping: Rc::new(Cell::new(false)),
            };
            // SAFETY: static C strings; floating match dies with bus, before sleeping.
            let result = unsafe {
                sd_bus_match_signal(
                    raw,
                    null_mut(),
                    c"org.freedesktop.login1".as_ptr(),
                    c"/org/freedesktop/login1".as_ptr(),
                    c"org.freedesktop.login1.Manager".as_ptr(),
                    c"PrepareForSleep".as_ptr(),
                    prepare,
                    Rc::as_ptr(&bus.sleeping).cast_mut().cast(),
                )
            };
            (fd >= 0 && result >= 0 && bus.drain()).then_some(bus)
        }

        pub(super) fn drain(&self) -> bool {
            loop {
                // SAFETY: single-threaded live bus; null discards unhandled messages.
                match unsafe { sd_bus_process(self.raw, null_mut()) } {
                    0 => return true,
                    n if n < 0 => return false,
                    _ => (),
                }
            }
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            // SAFETY: release the sole reference from sd_bus_open_system.
            unsafe { sd_bus_unref(self.raw) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn split_events_and_disconnect() -> io::Result<()> {
        let (events, mut writer) = UnixStream::pair()?;
        events.set_nonblocking(true)?;
        let fd = events.as_raw_fd();
        let mut policy = Policy {
            hypr: Some(Hypr {
                events,
                control: PathBuf::new(),
                partial: Vec::new(),
                covered: HashSet::from(["DP".into()]),
                layers_dirty: false,
            }),
            x11: None,
            power: None,
            sleep: None,
            battery: false,
        };
        writer.write_all(b"focusedmon>>DP,1\nfull")?;
        policy.dispatch(fd);
        assert!(policy.covered("DP"));
        writer.write_all(b"screen>>0\n")?;
        policy.dispatch(fd);
        assert!(!policy.covered("DP"));
        drop(writer);
        policy.dispatch(fd);
        assert!(policy.fds().next().is_none());
        Ok(())
    }

    #[test]
    fn focus_is_not_coverage() {
        let monitors = [
            json!({"id":0,"name":"DP","focused":false,"activeWorkspace":{"id":1}}),
            json!({"id":1,"name":"HDMI","focused":true,"activeWorkspace":{"id":2}}),
        ];
        let mut c = json!({"monitor":0,"mapped":true,"hidden":false,"workspace":{"id":1},
                           "fullscreen":2,"fullscreenClient":0});
        assert_eq!(
            fullscreen(&monitors, &[c.clone()]),
            HashSet::from(["DP".into()])
        );
        c["fullscreenClient"] = json!(2);
        for mode in [json!(0), json!(1), json!(false)] {
            c["fullscreen"] = mode;
            assert!(fullscreen(&monitors, &[c.clone()]).is_empty());
        }
        assert!(!relevant(b"focusedmon>>DP,1"));
        assert!(relevant(b"fullscreen>>0"));
        assert!(is_layer_event(b"openlayer>>omarchy-background"));
        assert!(is_layer_event(b"closelayer>>omarchy-background"));
        assert!(!is_layer_event(b"openwindow>>1234"));
    }

    #[test]
    fn only_visible_workspaces_count() {
        let mut m =
            json!({"id":1,"name":"DP","activeWorkspace":{"id":2},"specialWorkspace":{"id":0}});
        let mut c =
            json!({"monitor":1,"mapped":true,"hidden":false,"workspace":{"id":-99},"fullscreen":2});
        assert!(fullscreen(&[m.clone()], &[c.clone()]).is_empty());
        m["specialWorkspace"]["id"] = json!(-99);
        assert!(fullscreen(&[m.clone()], &[c.clone()]).contains("DP"));
        c["hidden"] = json!(true);
        assert!(fullscreen(&[m], &[c]).is_empty());
    }
}
