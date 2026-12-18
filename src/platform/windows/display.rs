use super::{HdrKind, OutputInfo, Signals, policy::Policy, wgl};
use crate::{ipc::Server, platform::WakeEvents};
use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
    rc::Rc,
    sync::OnceLock,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM},
    Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW, ScreenToClient,
    },
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{INFINITE, WaitForSingleObject},
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows,
        FindWindowExW, FindWindowW, GWLP_USERDATA, GetWindowLongPtrW, HWND_BOTTOM, MSG,
        MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
        RegisterClassW, SMTO_NORMAL, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SendMessageTimeoutW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
        TranslateMessage, WM_DISPLAYCHANGE, WM_POWERBROADCAST, WNDCLASSW, WS_CHILD,
        WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_NOPARENTNOTIFY, WS_POPUP,
        WS_VISIBLE,
    },
};

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

struct EventSink {
    displays_dirty: bool,
    power_events: Vec<usize>,
}

struct MonitorEntry {
    id: u32,
    name: String,
    rect: RECT,
    hwnd: HWND,
}

impl MonitorEntry {
    fn width(&self) -> u32 {
        (self.rect.right - self.rect.left).max(1) as u32
    }

    fn height(&self) -> u32 {
        (self.rect.bottom - self.rect.top).max(1) as u32
    }
}

pub struct Display {
    host_hwnd: HWND,
    event_hwnd: HWND,
    sink: *mut EventSink,
    monitors: Vec<MonitorEntry>,
    ids_by_name: HashMap<String, u32>,
    next_id: u32,
}

impl Display {
    pub fn connect() -> Result<Self> {
        let host_hwnd = find_wallpaper_host()?;
        let event_class = event_class_atom()?;
        let _wall_class = wall_class_atom()?;

        let sink = Box::into_raw(Box::new(EventSink {
            displays_dirty: false,
            power_events: Vec::new(),
        }));

        // SAFETY: null() returns current module HINSTANCE.
        let hinst = unsafe { GetModuleHandleW(null()) };
        // SAFETY: event_class is registered; hidden top-level popup receives WM_DISPLAYCHANGE and WM_POWERBROADCAST.
        let event_hwnd = unsafe {
            CreateWindowExW(
                0,
                event_class as usize as *const u16,
                null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            )
        };
        if event_hwnd.is_null() {
            // SAFETY: sink was just allocated with Box::into_raw and never shared.
            unsafe {
                drop(Box::from_raw(sink));
            }
            anyhow::bail!("CreateWindowExW(event) failed: {}", unsafe {
                GetLastError()
            });
        }
        // SAFETY: event_hwnd is live on this thread; sink remains valid until Display::drop.
        unsafe {
            SetWindowLongPtrW(event_hwnd, GWLP_USERDATA, sink as isize);
        }

        let mut disp = Self {
            host_hwnd,
            event_hwnd,
            sink,
            monitors: Vec::new(),
            ids_by_name: HashMap::new(),
            next_id: 1,
        };
        disp.refresh_monitors()?;
        Ok(disp)
    }

    pub fn outputs(&self) -> Vec<OutputInfo> {
        self.monitors
            .iter()
            .map(|m| OutputInfo {
                id: m.id,
                name: m.name.clone(),
                width: m.width(),
                height: m.height(),
                powered: true,
                ready: true,
                timings: None,
            })
            .collect()
    }

    pub fn create_gl_context(&self) -> Result<Rc<wgl::Context>> {
        wgl::Context::new()
    }

    pub fn create_window(
        &self,
        ctx: &Rc<wgl::Context>,
        id: u32,
        w: u32,
        h: u32,
    ) -> Result<wgl::Window> {
        let m = self
            .monitors
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| anyhow::anyhow!("missing output {id}"))?;
        // SAFETY: m.hwnd is a live wallpaper child window.
        unsafe {
            ShowWindow(m.hwnd, SW_SHOWNA);
        }
        ctx.window(m.hwnd, w, h)
    }

    pub fn dispatch(&mut self) -> Result<()> {
        pump_messages();
        // SAFETY: self.sink is exclusively owned by this Display on the main thread.
        let dirty = unsafe { std::mem::take(&mut (*self.sink).displays_dirty) };
        if dirty {
            self.refresh_monitors()?;
        }
        Ok(())
    }

    pub fn flush(&self) -> Result<()> {
        Ok(())
    }

    pub fn request_frame(&mut self, _id: u32) {}

    pub fn surface_hdr(&mut self, _id: u32, _kind: Option<HdrKind>) -> bool {
        false
    }

    pub fn unmap(&mut self, id: u32) {
        if let Some(m) = self.monitors.iter().find(|m| m.id == id) {
            // SAFETY: m.hwnd is a live child window.
            unsafe {
                ShowWindow(m.hwnd, SW_HIDE);
            }
        }
    }

    pub fn wait_events(
        &mut self,
        signals: &Signals,
        ipc: &Server,
        policy: &mut Policy,
        deadline: Option<Instant>,
    ) -> Result<WakeEvents> {
        let handles = [signals.event_handle(), ipc.event_handle()];
        let timeout_ms = deadline.map_or(INFINITE, |d| {
            d.saturating_duration_since(Instant::now())
                .as_millis()
                .min((INFINITE - 1) as u128) as u32
        });
        // SAFETY: handles contains 2 valid Win32 event handles.
        unsafe {
            MsgWaitForMultipleObjectsEx(
                handles.len() as u32,
                handles.as_ptr(),
                timeout_ms,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
        }
        pump_messages();
        // SAFETY: self.sink is exclusively owned by this Display on the main thread.
        let power_events = unsafe { std::mem::take(&mut (*self.sink).power_events) };
        for wp in power_events {
            policy.on_power_broadcast(wp);
        }
        // SAFETY: handles[0] and handles[1] are valid event handles; 0ms poll checks signaled state.
        let quit = unsafe { WaitForSingleObject(handles[0], 0) } == WAIT_OBJECT_0;
        let ipc_ready = unsafe { WaitForSingleObject(handles[1], 0) } == WAIT_OBJECT_0;
        Ok(WakeEvents {
            quit,
            ipc: ipc_ready,
        })
    }

    fn refresh_monitors(&mut self) -> Result<()> {
        let raw = enumerate_monitors()?;
        let wall_class = wall_class_atom()?;
        // SAFETY: null() returns current module HINSTANCE.
        let hinst = unsafe { GetModuleHandleW(null()) };

        let mut existing: HashMap<String, MonitorEntry> = self
            .monitors
            .drain(..)
            .map(|m| (m.name.clone(), m))
            .collect();

        for (name, rect) in raw {
            let mut pt = POINT {
                x: rect.left,
                y: rect.top,
            };
            // SAFETY: host_hwnd is a valid window; pt is on the stack.
            unsafe {
                ScreenToClient(self.host_hwnd, &mut pt);
            }
            let w = (rect.right - rect.left).max(1);
            let h = (rect.bottom - rect.top).max(1);

            if let Some(mut entry) = existing.remove(&name) {
                entry.rect = rect;
                // SAFETY: entry.hwnd is a live child window of host_hwnd.
                unsafe {
                    SetWindowPos(
                        entry.hwnd,
                        null_mut(),
                        pt.x,
                        pt.y,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                self.monitors.push(entry);
            } else {
                let id = *self.ids_by_name.entry(name.clone()).or_insert_with(|| {
                    let id = self.next_id;
                    self.next_id += 1;
                    id
                });
                // SAFETY: wall_class is registered; host_hwnd is the desktop wallpaper host.
                let hwnd = unsafe {
                    CreateWindowExW(
                        WS_EX_NOACTIVATE | WS_EX_NOPARENTNOTIFY,
                        wall_class as usize as *const u16,
                        null(),
                        WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                        pt.x,
                        pt.y,
                        w,
                        h,
                        self.host_hwnd,
                        null_mut(),
                        hinst,
                        null(),
                    )
                };
                ensure!(
                    !hwnd.is_null(),
                    "CreateWindowExW(wallpaper) failed: {}",
                    unsafe { GetLastError() }
                );
                // Place at bottom of host's child z-order (behind SHELLDLL_DefView if sharing Progman).
                // SAFETY: hwnd is a child of host_hwnd.
                unsafe {
                    SetWindowPos(
                        hwnd,
                        HWND_BOTTOM,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                self.monitors.push(MonitorEntry {
                    id,
                    name,
                    rect,
                    hwnd,
                });
            }
        }

        // Destroy windows for disconnected monitors.
        for (_, old) in existing {
            // SAFETY: old.hwnd is a live child window owned by this Display.
            unsafe {
                DestroyWindow(old.hwnd);
            }
        }
        Ok(())
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        for m in self.monitors.drain(..) {
            // SAFETY: m.hwnd is owned by this Display.
            unsafe {
                DestroyWindow(m.hwnd);
            }
        }
        if !self.event_hwnd.is_null() {
            // SAFETY: clear GWLP_USERDATA before destroying event_hwnd and freeing sink.
            unsafe {
                SetWindowLongPtrW(self.event_hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.event_hwnd);
            }
        }
        if !self.sink.is_null() {
            // SAFETY: event_hwnd is destroyed, so wndproc can no longer access self.sink.
            unsafe {
                drop(Box::from_raw(self.sink));
            }
        }
    }
}

fn pump_messages() {
    // SAFETY: MSG is POD and filled by PeekMessageW.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: standard Win32 non-blocking message loop for the current thread.
    while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
        // SAFETY: msg was populated by PeekMessageW.
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn event_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: GWLP_USERDATA stores either 0 or a valid *mut EventSink while event_hwnd is live.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut EventSink;
    if !ptr.is_null() {
        // SAFETY: ptr is valid on this thread until Display::drop clears GWLP_USERDATA.
        let sink = unsafe { &mut *ptr };
        match msg {
            WM_DISPLAYCHANGE => sink.displays_dirty = true,
            WM_POWERBROADCAST => sink.power_events.push(wparam),
            _ => {}
        }
    }
    // SAFETY: forward all messages to DefWindowProcW.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn event_class_atom() -> Result<u16> {
    static ATOM: OnceLock<u16> = OnceLock::new();
    if let Some(&a) = ATOM.get() {
        return Ok(a);
    }
    let name = to_wide("OmawallEventListener");
    // SAFETY: null() returns current module HINSTANCE.
    let hinst = unsafe { GetModuleHandleW(null()) };
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(event_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: name.as_ptr(),
    };
    // SAFETY: wc has static class name and valid wndproc.
    let atom = unsafe { RegisterClassW(&wc) };
    ensure!(atom != 0, "RegisterClassW(event) failed: {}", unsafe {
        GetLastError()
    });
    Ok(*ATOM.get_or_init(|| atom))
}

fn wall_class_atom() -> Result<u16> {
    static ATOM: OnceLock<u16> = OnceLock::new();
    if let Some(&a) = ATOM.get() {
        return Ok(a);
    }
    let name = to_wide("OmawallWallpaper");
    // SAFETY: null() returns current module HINSTANCE.
    let hinst = unsafe { GetModuleHandleW(null()) };
    let wc = WNDCLASSW {
        style: windows_sys::Win32::UI::WindowsAndMessaging::CS_OWNDC,
        lpfnWndProc: Some(DefWindowProcW),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: name.as_ptr(),
    };
    // SAFETY: wc has static class name and DefWindowProcW.
    let atom = unsafe { RegisterClassW(&wc) };
    ensure!(atom != 0, "RegisterClassW(wall) failed: {}", unsafe {
        GetLastError()
    });
    Ok(*ATOM.get_or_init(|| atom))
}

pub(crate) fn enumerate_monitors() -> Result<Vec<(String, RECT)>> {
    unsafe extern "system" fn proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> i32 {
        // SAFETY: lparam points to our stack Vec<(String, RECT)> for the duration of EnumDisplayMonitors.
        let out = unsafe { &mut *(lparam as *mut Vec<(String, RECT)>) };
        // SAFETY: MONITORINFOEXW is POD; cbSize is set before GetMonitorInfoW.
        let mut mi: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: hmon is a valid monitor handle and mi is properly sized.
        if unsafe { GetMonitorInfoW(hmon, (&raw mut mi.monitorInfo).cast()) } != 0 {
            let end = mi
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(mi.szDevice.len());
            let name = String::from_utf16_lossy(&mi.szDevice[..end]);
            out.push((name, mi.monitorInfo.rcMonitor));
        }
        1
    }

    let mut list: Vec<(String, RECT)> = Vec::new();
    // SAFETY: proc and &mut list remain valid for the synchronous EnumDisplayMonitors call.
    let ok =
        unsafe { EnumDisplayMonitors(null_mut(), null(), Some(proc), (&raw mut list) as isize) };
    ensure!(ok != 0, "EnumDisplayMonitors failed");
    Ok(list)
}

fn find_wallpaper_host() -> Result<HWND> {
    let progman_cls = to_wide("Progman");
    // SAFETY: progman_cls is NUL-terminated UTF-16.
    let progman = unsafe { FindWindowW(progman_cls.as_ptr(), null()) };
    ensure!(!progman.is_null(), "Progman desktop window not found");

    // Ask Explorer to spawn the background WorkerW behind desktop icons (0x052C).
    let mut result = 0usize;
    // SAFETY: progman is a live Explorer window; 1000ms timeout prevents hangs.
    unsafe {
        SendMessageTimeoutW(progman, 0x052C, 0xD, 0x1, SMTO_NORMAL, 1000, &mut result);
    }

    unsafe extern "system" fn find_workerw(hwnd: HWND, lparam: LPARAM) -> i32 {
        let defview_cls = to_wide("SHELLDLL_DefView");
        // SAFETY: hwnd is a live top-level window; defview_cls is NUL-terminated UTF-16.
        let defview = unsafe { FindWindowExW(hwnd, null_mut(), defview_cls.as_ptr(), null()) };
        if !defview.is_null() {
            let workerw_cls = to_wide("WorkerW");
            // SAFETY: find the sibling WorkerW immediately following the window owning SHELLDLL_DefView.
            let worker = unsafe { FindWindowExW(null_mut(), hwnd, workerw_cls.as_ptr(), null()) };
            if !worker.is_null() {
                // SAFETY: lparam points to our stack HWND out-slot.
                unsafe {
                    *(lparam as *mut HWND) = worker;
                }
                return 0;
            }
        }
        1
    }

    let mut workerw: HWND = null_mut();
    // SAFETY: find_workerw and &mut workerw are valid for synchronous EnumWindows.
    unsafe {
        EnumWindows(Some(find_workerw), (&raw mut workerw) as isize);
    }
    if !workerw.is_null() {
        return Ok(workerw);
    }

    // Windows 11 24H2+ places WorkerW as a child of Progman behind SHELLDLL_DefView.
    let workerw_cls = to_wide("WorkerW");
    // SAFETY: progman is live; workerw_cls is NUL-terminated UTF-16.
    let child_worker = unsafe { FindWindowExW(progman, null_mut(), workerw_cls.as_ptr(), null()) };
    if !child_worker.is_null() {
        return Ok(child_worker);
    }
    Ok(progman)
}
