use std::{io, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFOEXW, MonitorFromWindow},
    System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
    UI::WindowsAndMessaging::{
        GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowRect,
        IsIconic, IsWindowVisible, PBT_APMPOWERSTATUSCHANGE, PBT_APMRESUMEAUTOMATIC,
        PBT_APMRESUMESUSPEND, PBT_APMSUSPEND,
    },
};

pub struct Policy {
    battery: bool,
    sleeping: bool,
}

impl Policy {
    pub fn new() -> Self {
        Self {
            battery: query_on_battery(),
            sleeping: false,
        }
    }

    pub fn take_layers_changed(&mut self) -> bool {
        false
    }

    pub fn background_owner(&self) -> io::Result<Option<String>> {
        Ok(None)
    }

    pub fn covered(&self, name: &str) -> bool {
        foreground_fullscreen_monitor().is_some_and(|mon| mon == name)
    }

    pub fn on_battery(&self) -> bool {
        self.battery
    }

    pub fn suspended(&self) -> bool {
        self.sleeping
    }

    pub(crate) fn on_power_broadcast(&mut self, wparam: usize) {
        match wparam as u32 {
            PBT_APMSUSPEND => self.sleeping = true,
            PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC => {
                self.sleeping = false;
                self.battery = query_on_battery();
            }
            PBT_APMPOWERSTATUSCHANGE => self.battery = query_on_battery(),
            _ => {}
        }
    }
}

fn query_on_battery() -> bool {
    // SAFETY: SYSTEM_POWER_STATUS is POD and filled by GetSystemPowerStatus.
    let mut sps: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: sps is a valid out-pointer.
    if unsafe { GetSystemPowerStatus(&mut sps) } == 0 {
        return false;
    }
    // ACLineStatus == 0 means offline (on battery); BatteryFlag 128 means no system battery.
    sps.ACLineStatus == 0 && (sps.BatteryFlag & 128) == 0
}

fn foreground_fullscreen_monitor() -> Option<String> {
    // SAFETY: Win32 window queries take no pointers or validated stack pointers.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null()
            || hwnd == GetDesktopWindow()
            || hwnd == GetShellWindow()
            || IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
        {
            return None;
        }
        let mut cls = [0u16; 64];
        let len = GetClassNameW(hwnd, cls.as_mut_ptr(), cls.len() as i32);
        if len > 0 {
            let name = String::from_utf16_lossy(&cls[..len as usize]);
            if matches!(
                name.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return None;
            }
        }
        let mut wr: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut wr) == 0 {
            return None;
        }
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        if hmon.is_null() {
            return None;
        }
        let mut mi: MONITORINFOEXW = std::mem::zeroed();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, (&raw mut mi.monitorInfo).cast()) == 0 {
            return None;
        }
        let mon = mi.monitorInfo.rcMonitor;
        if wr.left <= mon.left
            && wr.top <= mon.top
            && wr.right >= mon.right
            && wr.bottom >= mon.bottom
        {
            let end = mi
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(mi.szDevice.len());
            return Some(String::from_utf16_lossy(&mi.szDevice[..end]));
        }
    }
    None
}

// Keep null_mut import used if needed.
const _: fn() -> *mut std::ffi::c_void = null_mut;
