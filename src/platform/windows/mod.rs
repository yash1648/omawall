pub mod autostart;
pub mod display;
pub mod policy;
pub mod wgl;

use super::{HdrKind, OutputInfo, WakeEvents};
use anyhow::{Result, bail, ensure};
use std::{
    env,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
    System::{
        Console::{
            CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT,
            CTRL_SHUTDOWN_EVENT, SetConsoleCtrlHandler,
        },
        Threading::{
            CreateEventW, INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, SetEvent, WaitForSingleObject,
        },
    },
    UI::WindowsAndMessaging::{SPI_GETDESKWALLPAPER, SystemParametersInfoW},
};

pub const IS_GLES: bool = false;

pub fn proc_address(name: &str) -> *const std::ffi::c_void {
    wgl::proc_address(name)
}

pub type GlContext = wgl::Context;
pub type GlWindow = wgl::Window;
pub type Policy = policy::Policy;
pub type Display = display::Display;

static SIGNAL_EVENT: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> i32 {
    if matches!(
        ctrl_type,
        CTRL_C_EVENT
            | CTRL_BREAK_EVENT
            | CTRL_CLOSE_EVENT
            | CTRL_LOGOFF_EVENT
            | CTRL_SHUTDOWN_EVENT
    ) {
        let raw = SIGNAL_EVENT.load(Ordering::Acquire);
        if raw != 0 {
            // SAFETY: raw is a live manual-reset event HANDLE until Signals::drop clears SIGNAL_EVENT.
            unsafe {
                SetEvent(raw as HANDLE);
            }
            return 1;
        }
    }
    0
}

pub struct Signals {
    event: HANDLE,
}

impl Signals {
    pub fn new() -> Result<Self> {
        // SAFETY: manual-reset, initially unsignaled anonymous Win32 event.
        let event = unsafe { CreateEventW(null_mut(), 1, 0, null()) };
        ensure!(!event.is_null(), "CreateEventW(signals) failed");
        SIGNAL_EVENT.store(event as usize, Ordering::Release);
        // SAFETY: console_ctrl_handler has the exact Win32 PHANDLER_ROUTINE signature.
        if unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), 1) } == 0 {
            SIGNAL_EVENT.store(0, Ordering::Release);
            // SAFETY: event is a valid owned handle.
            unsafe {
                CloseHandle(event);
            }
            bail!("SetConsoleCtrlHandler failed");
        }
        Ok(Self { event })
    }

    pub(crate) fn event_handle(&self) -> HANDLE {
        self.event
    }

    pub fn wait_timeout(&self, timeout: Duration) -> Result<bool> {
        let ms = timeout.as_millis().min((INFINITE - 1) as u128) as u32;
        // SAFETY: self.event is a valid Win32 event handle.
        Ok(unsafe { WaitForSingleObject(self.event, ms) } == WAIT_OBJECT_0)
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        // SAFETY: unregister handler and clear global handle before closing event.
        unsafe {
            SetConsoleCtrlHandler(Some(console_ctrl_handler), 0);
        }
        SIGNAL_EVENT.store(0, Ordering::Release);
        if !self.event.is_null() {
            // SAFETY: self.event is a valid owned Win32 handle.
            unsafe {
                CloseHandle(self.event);
            }
        }
    }
}

pub fn handoff(_stop: bool) -> Result<()> {
    Ok(())
}

pub fn reclaim_memory() {}

pub fn wait_pid_gone(pid: u32, timeout: Duration) -> bool {
    // SAFETY: OpenProcess with PROCESS_SYNCHRONIZE is safe for any PID.
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        return true;
    }
    let ms = timeout.as_millis().min((INFINITE - 1) as u128) as u32;
    // SAFETY: handle is a valid process handle owned here.
    let rc = unsafe { WaitForSingleObject(handle, ms) };
    // SAFETY: handle is valid and no longer needed.
    unsafe {
        CloseHandle(handle);
    }
    rc == WAIT_OBJECT_0
}

pub fn ensure_gpu_env() -> Result<()> {
    Ok(())
}

pub fn doctor_display() -> Result<()> {
    let mons = display::enumerate_monitors()?;
    println!("wgl/workerw: available, outputs={}", mons.len());
    Ok(())
}

pub fn theme_background_path() -> Result<String> {
    let mut buf = [0u16; 512];
    // SAFETY: buf is a writable UTF-16 buffer of length buf.len().
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            buf.as_mut_ptr().cast(),
            0,
        )
    };
    ensure!(
        ok != 0,
        "SystemParametersInfoW(SPI_GETDESKWALLPAPER) failed"
    );
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..end]);
    ensure!(!path.is_empty(), "no desktop wallpaper configured");
    Ok(path)
}

pub fn extra_candidate_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(profile) = env::var_os("USERPROFILE").map(PathBuf::from) {
        dirs.push(profile.join("Pictures"));
        dirs.push(profile.join("Pictures/Wallpapers"));
    }
    dirs
}

pub fn autostart_cmd(args: &[String]) -> Result<String> {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["enable"] => autostart::enable(),
        ["disable"] => autostart::disable(),
        ["status"] => Ok(format!("autostart: {}", autostart::status())),
        _ => bail!("usage: omawall autostart <enable|disable|status>"),
    }
}
