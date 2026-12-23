//! Native Win32 GUI host for Omawall's portable `App` (zero GUI toolkit dependencies).

use super::{
    app::{App, Clipboard, GuiHost, HostEvent, Key},
    thumb::ThumbLoader,
};
use anyhow::{Result, ensure};
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, GlobalFree, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, DIB_RGB_COLORS, EndPaint, InvalidateRect,
        PAINTSTRUCT, SRCCOPY, StretchDIBits, UpdateWindow,
    },
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
        },
        LibraryLoader::GetModuleHandleW,
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    },
    UI::{
        Controls::WM_MOUSELEAVE,
        Input::KeyboardAndMouse::{
            TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_BACK, VK_DOWN, VK_ESCAPE, VK_NEXT,
            VK_PRIOR, VK_RETURN, VK_UP,
        },
        Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP},
        WindowsAndMessaging::{
            CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
            GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW, IDC_ARROW, KillTimer,
            LoadCursorW, MINMAXINFO, MSG, RegisterClassW, SetTimer, SetWindowLongPtrW,
            TranslateMessage, WM_CHAR, WM_CLOSE, WM_DROPFILES, WM_GETMINMAXINFO, WM_KEYDOWN,
            WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW,
            WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        },
    },
};

const CF_UNICODETEXT: u32 = 13;
const TIMER_THUMBS: usize = 1;
const TIMER_STATUS: usize = 2;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

struct WinHost;

impl Clipboard for WinHost {
    fn get_text(&self) -> Option<String> {
        // SAFETY: OpenClipboard(null_mut()) opens the clipboard for the current task.
        if unsafe { OpenClipboard(null_mut()) } == 0 {
            return None;
        }
        // SAFETY: clipboard is open; CF_UNICODETEXT returns an HGLOBAL owned by the system.
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
        let text = if !handle.is_null() {
            // SAFETY: handle is a valid HGLOBAL from GetClipboardData.
            let ptr = unsafe { GlobalLock(handle as HGLOBAL) } as *const u16;
            let out = if !ptr.is_null() {
                let mut len = 0usize;
                // SAFETY: CF_UNICODETEXT data is NUL-terminated UTF-16.
                while unsafe { *ptr.add(len) } != 0 {
                    len += 1;
                }
                // SAFETY: ptr is valid for `len` u16 units while locked.
                let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
                Some(String::from_utf16_lossy(slice))
            } else {
                None
            };
            // SAFETY: handle was locked with GlobalLock.
            unsafe {
                GlobalUnlock(handle as HGLOBAL);
            }
            out
        } else {
            None
        };
        // SAFETY: clipboard was opened above.
        unsafe {
            CloseClipboard();
        }
        text
    }

    fn set_text(&mut self, text: &str) {
        let wide = to_wide(text);
        let bytes = std::mem::size_of_val(wide.as_slice());
        // SAFETY: allocate GMEM_MOVEABLE global memory for SetClipboardData.
        let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
        if hmem.is_null() {
            return;
        }
        // SAFETY: hmem is a valid newly allocated HGLOBAL.
        let ptr = unsafe { GlobalLock(hmem) } as *mut u16;
        if ptr.is_null() {
            // SAFETY: hmem was allocated by GlobalAlloc and is not owned by the clipboard.
            unsafe {
                GlobalFree(hmem);
            }
            return;
        }
        // SAFETY: ptr has `wide.len()` u16 capacity and does not overlap `wide`.
        unsafe {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            GlobalUnlock(hmem);
        }
        // SAFETY: OpenClipboard(null_mut()) opens clipboard for the current task.
        if unsafe { OpenClipboard(null_mut()) } != 0 {
            // SAFETY: clipboard is open; on non-null SetClipboardData return, Windows owns hmem.
            let owned = unsafe {
                EmptyClipboard();
                let res = SetClipboardData(CF_UNICODETEXT, hmem);
                CloseClipboard();
                !res.is_null()
            };
            if !owned {
                // SAFETY: SetClipboardData failed, so hmem is still owned by us.
                unsafe {
                    GlobalFree(hmem);
                }
            }
        } else {
            // SAFETY: OpenClipboard failed, so hmem was never handed to the clipboard.
            unsafe {
                GlobalFree(hmem);
            }
        }
    }
}

impl GuiHost for WinHost {
    fn fallback_monitors(&self) -> Vec<String> {
        crate::platform::windows::display::enumerate_monitors()
            .map(|v| v.into_iter().map(|(name, _)| name).collect())
            .unwrap_or_default()
    }

    fn clipboard(&mut self) -> Option<&mut dyn Clipboard> {
        Some(self)
    }
}

struct WinState {
    app: App,
    host: WinHost,
    tracking_leave: bool,
}

impl WinState {
    fn present(&mut self, hwnd: HWND) {
        if !self.app.is_dirty() {
            return;
        }
        self.app.render();
        // SAFETY: hwnd is a live window owned by this thread.
        unsafe {
            InvalidateRect(hwnd, null(), 0);
            UpdateWindow(hwnd);
        }
        self.app.clear_dirty();
    }
}

pub fn run() -> Result<()> {
    let class = gui_class_atom()?;
    let title = to_wide("Omawall");
    // SAFETY: null() returns current module HINSTANCE.
    let hinst = unsafe { GetModuleHandleW(null()) };
    // SAFETY: class is registered; standard overlapped resizable window.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class as usize as *const u16,
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1080,
            700,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        )
    };
    ensure!(!hwnd.is_null(), "CreateWindowExW(gui) failed: {}", unsafe {
        GetLastError()
    });
    // SAFETY: hwnd is a valid top-level window created above.
    unsafe {
        DragAcceptFiles(hwnd, 1);
    }

    let loader = ThumbLoader::spawn()?;
    let mut host = WinHost;
    let mut app = App::new(loader, &host);

    // Sync initial client size with the created window.
    // SAFETY: RECT is POD and filled by GetClientRect.
    let mut rc = unsafe { std::mem::zeroed() };
    // SAFETY: hwnd is live and rc is on the stack.
    if unsafe { GetClientRect(hwnd, &mut rc) } != 0 {
        let w = (rc.right - rc.left).max(820);
        let h = (rc.bottom - rc.top).max(560);
        app.handle_event(
            HostEvent::Resize {
                width: w,
                height: h,
            },
            &host,
        );
    }
    let _ = &mut host;

    let state = Box::into_raw(Box::new(WinState {
        app,
        host: WinHost,
        tracking_leave: false,
    }));
    // SAFETY: hwnd is live on this thread; state remains valid until DestroyWindow + cleanup.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
        SetTimer(hwnd, TIMER_THUMBS, 50, None);
        SetTimer(hwnd, TIMER_STATUS, 2000, None);
    }

    // SAFETY: state is exclusively owned on this thread while message loop runs.
    unsafe {
        (*state).present(hwnd);
    }

    // SAFETY: MSG is POD and filled by GetMessageW.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: state is live on this thread.
        if unsafe { (*state).app.should_quit() } {
            break;
        }
        // SAFETY: GetMessageW blocks until a message (including WM_TIMER) arrives.
        let rc = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if rc <= 0 {
            break;
        }
        // SAFETY: msg was populated by GetMessageW.
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            (*state).present(hwnd);
        }
    }

    // SAFETY: kill timers, clear GWLP_USERDATA, destroy window, and free WinState.
    unsafe {
        KillTimer(hwnd, TIMER_THUMBS);
        KillTimer(hwnd, TIMER_STATUS);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        DestroyWindow(hwnd);
        drop(Box::from_raw(state));
    }
    Ok(())
}

unsafe extern "system" fn gui_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_GETMINMAXINFO {
        // SAFETY: lparam points to a valid MINMAXINFO struct for WM_GETMINMAXINFO.
        let info = unsafe { &mut *(lparam as *mut MINMAXINFO) };
        info.ptMinTrackSize.x = 820;
        info.ptMinTrackSize.y = 560;
        return 0;
    }

    // SAFETY: GWLP_USERDATA stores either 0 or a valid *mut WinState while hwnd is live.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WinState;
    if ptr.is_null() {
        // SAFETY: forward to DefWindowProcW before WinState is attached or after detach.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    // SAFETY: ptr is exclusively accessed on the GUI thread.
    let state = unsafe { &mut *ptr };

    match msg {
        WM_SIZE => {
            let w = (lparam & 0xffff) as i16 as i32;
            let h = ((lparam >> 16) & 0xffff) as i16 as i32;
            if w > 0 && h > 0 {
                state.app.handle_event(
                    HostEvent::Resize {
                        width: w.max(820),
                        height: h.max(560),
                    },
                    &state.host,
                );
                state.present(hwnd);
            }
            0
        }
        WM_MOUSEMOVE => {
            if !state.tracking_leave {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: tme is properly sized and hwnd is live.
                unsafe {
                    TrackMouseEvent(&mut tme);
                }
                state.tracking_leave = true;
            }
            let x = (lparam & 0xffff) as i16 as i32;
            let y = ((lparam >> 16) & 0xffff) as i16 as i32;
            state
                .app
                .handle_event(HostEvent::PointerMove { x, y }, &state.host);
            0
        }
        WM_MOUSELEAVE => {
            state.tracking_leave = false;
            state.app.handle_event(HostEvent::PointerLeave, &state.host);
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xffff) as i16 as i32;
            let y = ((lparam >> 16) & 0xffff) as i16 as i32;
            state
                .app
                .handle_event(HostEvent::PointerDown { x, y }, &state.host);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xffff) as i16 as i32;
            // Win32 wheel delta is +120 per notch up; App expects positive delta_y for scroll down.
            let delta_y = (-delta * 3) / 120;
            if delta_y != 0 {
                state
                    .app
                    .handle_event(HostEvent::Scroll { delta_y }, &state.host);
            }
            0
        }
        WM_KEYDOWN => {
            let key = match wparam as u16 {
                VK_ESCAPE => Some(Key::Escape),
                VK_RETURN => Some(Key::Enter),
                VK_BACK => Some(Key::Backspace),
                VK_UP => Some(Key::Up),
                VK_DOWN => Some(Key::Down),
                VK_PRIOR => Some(Key::PageUp),
                VK_NEXT => Some(Key::PageDown),
                _ => None,
            };
            if let Some(k) = key {
                state
                    .app
                    .handle_event(HostEvent::KeyDown { key: k }, &state.host);
            }
            0
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam as u32)
                && !ch.is_control()
            {
                state
                    .app
                    .handle_event(HostEvent::KeyDown { key: Key::Char(ch) }, &state.host);
            }
            0
        }
        WM_TIMER => {
            match wparam {
                TIMER_THUMBS => {
                    state.app.drain_thumbs();
                }
                TIMER_STATUS => {
                    state.app.refresh_status(&state.host);
                }
                _ => {}
            }
            0
        }
        WM_PAINT => {
            // SAFETY: PAINTSTRUCT is POD and filled by BeginPaint.
            let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
            // SAFETY: hwnd is live; BeginPaint must be paired with EndPaint.
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !hdc.is_null() {
                let canvas = state.app.canvas();
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: canvas.width,
                        // Negative height specifies a top-down DIB matching Canvas row order.
                        biHeight: -canvas.height,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        biSizeImage: 0,
                        biXPelsPerMeter: 0,
                        biYPelsPerMeter: 0,
                        biClrUsed: 0,
                        biClrImportant: 0,
                    },
                    bmiColors: [unsafe { std::mem::zeroed() }],
                };
                // SAFETY: canvas.pixels holds width * height * 4 bytes of BGRA/ARGB8888 pixels.
                unsafe {
                    StretchDIBits(
                        hdc,
                        0,
                        0,
                        canvas.width,
                        canvas.height,
                        0,
                        0,
                        canvas.width,
                        canvas.height,
                        canvas.pixels.as_ptr().cast(),
                        &bmi,
                        DIB_RGB_COLORS,
                        SRCCOPY,
                    );
                }
            }
            // SAFETY: pairs with BeginPaint above.
            unsafe {
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_DROPFILES => {
            let hdrop = wparam as HDROP;
            // SAFETY: hdrop is the HDROP handle delivered by WM_DROPFILES.
            let count = unsafe { DragQueryFileW(hdrop, u32::MAX, null_mut(), 0) };
            if count > 0 {
                // SAFETY: querying length of first dropped path.
                let len = unsafe { DragQueryFileW(hdrop, 0, null_mut(), 0) } as usize;
                if len > 0 {
                    let mut buf = vec![0u16; len + 1];
                    // SAFETY: buf has len + 1 capacity for the null-terminated UTF-16 path.
                    let copied =
                        unsafe { DragQueryFileW(hdrop, 0, buf.as_mut_ptr(), (len + 1) as u32) };
                    if copied > 0 {
                        let path =
                            std::path::PathBuf::from(OsString::from_wide(&buf[..copied as usize]));
                        state
                            .app
                            .handle_event(HostEvent::DropFile { path }, &state.host);
                    }
                }
            }
            // SAFETY: DragFinish releases the HDROP handle allocated by Explorer.
            unsafe {
                DragFinish(hdrop);
            }
            0
        }
        WM_CLOSE => {
            state
                .app
                .handle_event(HostEvent::CloseRequested, &state.host);
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn gui_class_atom() -> Result<u16> {
    static ATOM: OnceLock<u16> = OnceLock::new();
    if let Some(&a) = ATOM.get() {
        return Ok(a);
    }
    let name = to_wide("OmawallGui");
    // SAFETY: null() returns current module HINSTANCE.
    let hinst = unsafe { GetModuleHandleW(null()) };
    // SAFETY: IDC_ARROW is a standard system cursor resource.
    let cursor = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
    let wc = WNDCLASSW {
        style: windows_sys::Win32::UI::WindowsAndMessaging::CS_HREDRAW
            | windows_sys::Win32::UI::WindowsAndMessaging::CS_VREDRAW,
        lpfnWndProc: Some(gui_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: null_mut(),
        hCursor: cursor,
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: name.as_ptr(),
    };
    // SAFETY: wc has static class name and valid gui_wndproc.
    let atom = unsafe { RegisterClassW(&wc) };
    ensure!(atom != 0, "RegisterClassW(gui) failed: {}", unsafe {
        GetLastError()
    });
    Ok(*ATOM.get_or_init(|| atom))
}
