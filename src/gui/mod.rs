//! Native GUI for Omawall (zero GUI toolkit dependencies).

mod app;
mod canvas;
mod font;
mod keys;
#[cfg(target_os = "macos")]
mod macos;
mod thumb;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "windows")]
mod windows;

use anyhow::Result;

pub fn run() -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        if crate::platform::linux::is_wayland() {
            wayland::run()
        } else if crate::platform::linux::is_x11() {
            x11::run()
        } else {
            anyhow::bail!("neither WAYLAND_DISPLAY nor DISPLAY is set")
        }
    }
    #[cfg(target_os = "windows")]
    {
        windows::run()
    }
    #[cfg(target_os = "macos")]
    {
        macos::run()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        anyhow::bail!("GUI host is not implemented for this operating system yet")
    }
}

#[cfg(test)]
mod tests {
    use super::{
        app::{expand_tilde, format_size},
        keys,
    };

    #[test]
    fn gui_helpers_and_keys() {
        assert_eq!(keys::evdev_to_char(30, false), Some('a'));
        assert_eq!(keys::evdev_to_char(30, true), Some('A'));
        assert_eq!(keys::evdev_to_char(53, false), Some('/'));
        assert_eq!(keys::evdev_to_char(41, true), Some('~'));
        assert_eq!(keys::evdev_to_char(52, false), Some('.'));
        assert_eq!(keys::evdev_to_char(12, false), Some('-'));
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(4096), "4 KB");
        assert_eq!(format_size(3 * 1024 * 1024), "3.0 MB");
        let tilde = expand_tilde("~/Pictures");
        assert!(tilde.ends_with("Pictures"));
    }
}
