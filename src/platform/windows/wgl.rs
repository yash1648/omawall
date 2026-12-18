use anyhow::{Result, ensure};
use std::{
    ffi::{CString, c_char, c_void},
    ptr::{null, null_mut},
    rc::Rc,
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HMODULE, HWND},
    Graphics::{
        Gdi::{GetDC, HDC, ReleaseDC},
        OpenGL::{
            ChoosePixelFormat, PFD_DOUBLEBUFFER, PFD_DRAW_TO_WINDOW, PFD_MAIN_PLANE,
            PFD_SUPPORT_OPENGL, PFD_TYPE_RGBA, PIXELFORMATDESCRIPTOR, SetPixelFormat, SwapBuffers,
            wglCreateContext, wglDeleteContext, wglGetCurrentDC, wglGetProcAddress, wglMakeCurrent,
        },
    },
    System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryA},
    UI::WindowsAndMessaging::{
        CS_OWNDC, CreateWindowExW, DestroyWindow, IsWindow, RegisterClassW, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOZORDER, SetWindowPos, WNDCLASSW, WS_POPUP,
    },
};

type WglCreateContextAttribsArb =
    unsafe extern "system" fn(HDC, *mut c_void, *const i32) -> *mut c_void;
type WglSwapIntervalExt = unsafe extern "system" fn(i32) -> i32;

const WGL_CONTEXT_MAJOR_VERSION_ARB: i32 = 0x2091;
const WGL_CONTEXT_MINOR_VERSION_ARB: i32 = 0x2092;
const WGL_CONTEXT_PROFILE_MASK_ARB: i32 = 0x9126;
const WGL_CONTEXT_CORE_PROFILE_BIT_ARB: i32 = 0x0001;

fn opengl32_module() -> HMODULE {
    static MOD: OnceLock<usize> = OnceLock::new();
    let addr = *MOD.get_or_init(|| {
        // SAFETY: "opengl32.dll\0" is a static NUL-terminated ASCII string.
        unsafe { LoadLibraryA(c"opengl32.dll".as_ptr().cast()) as usize }
    });
    addr as HMODULE
}

pub fn proc_address(name: &str) -> *const c_void {
    let Ok(cname) = CString::new(name) else {
        return null();
    };
    // SAFETY: cname is NUL-terminated; wglGetProcAddress is valid when a WGL context is current.
    let addr = unsafe { wglGetProcAddress(cname.as_ptr().cast()) };
    if let Some(p) = addr {
        let raw = p as usize;
        // wglGetProcAddress returns 0, 1, 2, 3, or -1 on failure for GL 1.1 core functions.
        if raw > 3 && raw != usize::MAX {
            return raw as *const c_void;
        }
    }
    let module = opengl32_module();
    if module.is_null() {
        return null();
    }
    // SAFETY: module is a loaded opengl32.dll HMODULE; cname is NUL-terminated.
    unsafe { GetProcAddress(module, cname.as_ptr().cast()).map_or(null(), |f| f as *const c_void) }
}

fn pixel_format_descriptor() -> PIXELFORMATDESCRIPTOR {
    PIXELFORMATDESCRIPTOR {
        nSize: std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as u16,
        nVersion: 1,
        dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
        iPixelType: PFD_TYPE_RGBA,
        cColorBits: 32,
        cRedBits: 0,
        cRedShift: 0,
        cGreenBits: 0,
        cGreenShift: 0,
        cBlueBits: 0,
        cBlueShift: 0,
        cAlphaBits: 8,
        cAlphaShift: 0,
        cAccumBits: 0,
        cAccumRedBits: 0,
        cAccumGreenBits: 0,
        cAccumBlueBits: 0,
        cAccumAlphaBits: 0,
        cDepthBits: 0,
        cStencilBits: 0,
        cAuxBuffers: 0,
        iLayerType: PFD_MAIN_PLANE as u8,
        bReserved: 0,
        dwLayerMask: 0,
        dwVisibleMask: 0,
        dwDamageMask: 0,
    }
}

fn set_pixel_format(hdc: HDC) -> Result<()> {
    let pfd = pixel_format_descriptor();
    // SAFETY: hdc is a valid window DC and pfd is initialized on the stack.
    let pf = unsafe { ChoosePixelFormat(hdc, &pfd) };
    ensure!(pf != 0, "ChoosePixelFormat failed: {}", unsafe {
        GetLastError()
    });
    // SAFETY: pf was returned by ChoosePixelFormat for this hdc.
    ensure!(
        unsafe { SetPixelFormat(hdc, pf, &pfd) } != 0,
        "SetPixelFormat failed: {}",
        unsafe { GetLastError() }
    );
    Ok(())
}

fn dummy_class_atom() -> Result<u16> {
    static CLASS_ATOM: OnceLock<u16> = OnceLock::new();
    if let Some(&atom) = CLASS_ATOM.get() {
        return Ok(atom);
    }
    let name: Vec<u16> = "OmawallWglDummy\0".encode_utf16().collect();
    // SAFETY: null_mut() returns the current module HINSTANCE.
    let hinst = unsafe { GetModuleHandleW(null()) };
    let wc = WNDCLASSW {
        style: CS_OWNDC,
        lpfnWndProc: Some(windows_sys::Win32::UI::WindowsAndMessaging::DefWindowProcW),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: name.as_ptr(),
    };
    // SAFETY: wc is a valid WNDCLASSW with DefWindowProcW and static class name.
    let atom = unsafe { RegisterClassW(&wc) };
    ensure!(atom != 0, "RegisterClassW(dummy) failed: {}", unsafe {
        GetLastError()
    });
    Ok(*CLASS_ATOM.get_or_init(|| atom))
}

pub struct Context {
    hglrc: *mut c_void,
    swap_interval: Option<WglSwapIntervalExt>,
}

impl Context {
    pub fn new() -> Result<Rc<Self>> {
        let atom = dummy_class_atom()?;
        // SAFETY: null_mut() returns current module HINSTANCE.
        let hinst = unsafe { GetModuleHandleW(null()) };
        // SAFETY: atom is a registered dummy window class; 1x1 hidden popup window.
        let dummy_hwnd = unsafe {
            CreateWindowExW(
                0,
                atom as usize as *const u16,
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            )
        };
        ensure!(!dummy_hwnd.is_null(), "CreateWindowExW(dummy) failed");
        // SAFETY: dummy_hwnd is a live window owned by this thread.
        let hdc = unsafe { GetDC(dummy_hwnd) };
        if hdc.is_null() {
            // SAFETY: dummy_hwnd is live.
            unsafe {
                DestroyWindow(dummy_hwnd);
            }
            anyhow::bail!("GetDC(dummy) failed");
        }

        let res = (|| -> Result<Self> {
            set_pixel_format(hdc)?;
            // SAFETY: hdc has a valid OpenGL pixel format set.
            let tmp_rc = unsafe { wglCreateContext(hdc) };
            ensure!(!tmp_rc.is_null(), "wglCreateContext failed");
            // SAFETY: hdc and tmp_rc belong to this thread.
            if unsafe { wglMakeCurrent(hdc, tmp_rc) } == 0 {
                // SAFETY: tmp_rc is valid and not current.
                unsafe {
                    wglDeleteContext(tmp_rc);
                }
                anyhow::bail!("wglMakeCurrent(dummy) failed");
            }

            let create_attribs = {
                // SAFETY: static NUL-terminated ASCII name; WGL context is current.
                let p = unsafe {
                    wglGetProcAddress(c"wglCreateContextAttribsARB".as_ptr().cast::<u8>())
                };
                p.map(|f| unsafe {
                    // SAFETY: wglCreateContextAttribsARB matches WglCreateContextAttribsArb signature.
                    std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        WglCreateContextAttribsArb,
                    >(f)
                })
            };
            let swap_interval = {
                // SAFETY: static NUL-terminated ASCII name; WGL context is current.
                let p = unsafe { wglGetProcAddress(c"wglSwapIntervalEXT".as_ptr().cast::<u8>()) };
                p.map(|f| unsafe {
                    // SAFETY: wglSwapIntervalEXT matches WglSwapIntervalExt signature.
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, WglSwapIntervalExt>(
                        f,
                    )
                })
            };

            let hglrc = if let Some(create_fn) = create_attribs {
                let attrs = [
                    WGL_CONTEXT_MAJOR_VERSION_ARB,
                    3,
                    WGL_CONTEXT_MINOR_VERSION_ARB,
                    3,
                    WGL_CONTEXT_PROFILE_MASK_ARB,
                    WGL_CONTEXT_CORE_PROFILE_BIT_ARB,
                    0,
                ];
                // SAFETY: hdc is current; attrs is 0-terminated.
                let core_rc = unsafe { create_fn(hdc, null_mut(), attrs.as_ptr()) };
                // SAFETY: unbind and delete temporary legacy context.
                unsafe {
                    wglMakeCurrent(null_mut(), null_mut());
                    wglDeleteContext(tmp_rc);
                }
                ensure!(
                    !core_rc.is_null(),
                    "OpenGL 3.3 Core context creation failed"
                );
                // SAFETY: bind core_rc briefly so initial GL loader calls can run if needed.
                unsafe {
                    wglMakeCurrent(hdc, core_rc);
                }
                core_rc
            } else {
                tmp_rc
            };

            // SAFETY: unbind before releasing dummy DC and destroying dummy window.
            unsafe {
                wglMakeCurrent(null_mut(), null_mut());
            }
            Ok(Self {
                hglrc,
                swap_interval,
            })
        })();

        // SAFETY: hdc and dummy_hwnd are owned by this function.
        unsafe {
            ReleaseDC(dummy_hwnd, hdc);
            DestroyWindow(dummy_hwnd);
        }
        res.map(Rc::new)
    }

    pub fn ten_bit(&self) -> bool {
        false
    }

    pub fn window(self: &Rc<Self>, hwnd: HWND, _w: u32, _h: u32) -> Result<Window> {
        // SAFETY: hwnd is a live wallpaper window owned by this thread.
        let hdc = unsafe { GetDC(hwnd) };
        ensure!(!hdc.is_null(), "GetDC(window) failed");
        if let Err(e) = set_pixel_format(hdc) {
            // SAFETY: hdc was just acquired from hwnd.
            unsafe {
                ReleaseDC(hwnd, hdc);
            }
            return Err(e);
        }
        let window = Window {
            context: Rc::clone(self),
            hwnd,
            hdc,
        };
        window.bind()?;
        if let Some(swap_interval) = self.swap_interval {
            // SAFETY: context is current on hdc; 0 disables blocking vsync in SwapBuffers.
            unsafe {
                swap_interval(0);
            }
        }
        Ok(window)
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        if !self.hglrc.is_null() {
            // SAFETY: all Window instances have been dropped (they hold Rc<Context>).
            unsafe {
                wglMakeCurrent(null_mut(), null_mut());
                wglDeleteContext(self.hglrc);
            }
        }
    }
}

pub struct Window {
    context: Rc<Context>,
    hwnd: HWND,
    hdc: HDC,
}

impl Window {
    pub fn resize(&self, w: u32, h: u32) {
        // SAFETY: self.hwnd is a live window owned by this thread.
        unsafe {
            SetWindowPos(
                self.hwnd,
                null_mut(),
                0,
                0,
                w as i32,
                h as i32,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub fn bind(&self) -> Result<()> {
        // SAFETY: self.hdc and self.context.hglrc are live and share the same pixel format.
        ensure!(
            unsafe { wglMakeCurrent(self.hdc, self.context.hglrc) } != 0,
            "wglMakeCurrent failed: {}",
            unsafe { GetLastError() }
        );
        Ok(())
    }

    pub fn swap(&self) -> Result<()> {
        // SAFETY: called after bind on this window's hdc.
        ensure!(
            unsafe { SwapBuffers(self.hdc) } != 0,
            "SwapBuffers failed: {}",
            unsafe { GetLastError() }
        );
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: unbind if this window's DC is currently active, then release DC
        // only if the HWND is still live (Display::refresh_monitors or Display::drop
        // may destroy the child HWND before Screen/Window drops).
        unsafe {
            if wglGetCurrentDC() == self.hdc {
                wglMakeCurrent(null_mut(), null_mut());
            }
            if IsWindow(self.hwnd) != 0 {
                ReleaseDC(self.hwnd, self.hdc);
            }
        }
    }
}

// Silence unused import warning if c_char is not used directly.
const _: Option<c_char> = None;
