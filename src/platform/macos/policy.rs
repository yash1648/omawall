use objc2::{
    AnyThread, DefinedClass, define_class, msg_send, rc::Retained, runtime::NSObject, sel,
};
use objc2_app_kit::{NSScreen, NSWorkspace};
use objc2_foundation::{MainThreadMarker, NSNotification, NSNotificationCenter, NSRect, ns_string};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    ffi::{c_char, c_void},
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

type CFTypeRef = *const c_void;
type CFArrayRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFStringRef = *const c_void;
type CFNumberRef = *const c_void;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CF_NUMBER_SINT32_TYPE: isize = 3;
const K_CF_NUMBER_FLOAT64_TYPE: isize = 6;

const K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY: u32 = 1 << 0;
const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS: u32 = 1 << 4;
const K_CG_NULL_WINDOW_ID: u32 = 0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: CFTypeRef);
    fn CFArrayGetCount(array: CFArrayRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, idx: isize) -> *const c_void;
    fn CFDictionaryGetValue(dict: CFDictionaryRef, key: *const c_void) -> *const c_void;
    fn CFStringCreateWithCString(
        alloc: CFTypeRef,
        c_str: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFStringCompare(a: CFStringRef, b: CFStringRef, options: usize) -> isize;
    fn CFNumberGetValue(number: CFNumberRef, the_type: isize, value_ptr: *mut c_void) -> bool;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> CFArrayRef;
    fn CGRectMakeWithDictionaryRepresentation(dict: CFDictionaryRef, rect: *mut CGRect) -> bool;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFArrayRef;
    fn IOPSGetPowerSourceDescription(blob: CFTypeRef, ps: CFTypeRef) -> CFDictionaryRef;
}

struct SleepIvars {
    sleeping: Arc<AtomicBool>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[name = "OmawallSleepObserver"]
    #[ivars = SleepIvars]
    struct SleepObserver;

    impl SleepObserver {
        #[unsafe(method(willSleep:))]
        fn will_sleep(&self, _notif: &NSNotification) {
            self.ivars().sleeping.store(true, Ordering::Relaxed);
        }

        #[unsafe(method(didWake:))]
        fn did_wake(&self, _notif: &NSNotification) {
            self.ivars().sleeping.store(false, Ordering::Relaxed);
        }
    }
);

impl SleepObserver {
    fn new(sleeping: Arc<AtomicBool>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(SleepIvars { sleeping });
        // SAFETY: `NSObject`'s designated initializer `init` is valid on `Self`.
        unsafe { msg_send![super(this), init] }
    }
}

pub struct Policy {
    sleeping: Arc<AtomicBool>,
    _observer: Option<Retained<SleepObserver>>,
    _workspace_nc: Option<Retained<NSNotificationCenter>>,
    cached_battery: Cell<(Instant, bool)>,
    cached_covered: RefCell<(Instant, HashSet<String>)>,
}

impl Policy {
    pub fn new() -> Self {
        let sleeping = Arc::new(AtomicBool::new(false));
        let (observer, workspace_nc) = if MainThreadMarker::new().is_some() {
            let obs = SleepObserver::new(sleeping.clone());
            let ws = NSWorkspace::sharedWorkspace();
            let nc = ws.notificationCenter();
            // SAFETY: `obs` implements `willSleep:` and `didWake:` taking one
            // `NSNotification` argument, and `nc` is retained for the lifetime of `Policy`.
            unsafe {
                nc.addObserver_selector_name_object(
                    &obs,
                    sel!(willSleep:),
                    Some(ns_string!("NSWorkspaceWillSleepNotification")),
                    None,
                );
                nc.addObserver_selector_name_object(
                    &obs,
                    sel!(didWake:),
                    Some(ns_string!("NSWorkspaceDidWakeNotification")),
                    None,
                );
            }
            (Some(obs), Some(nc))
        } else {
            (None, None)
        };

        let now = Instant::now();
        Self {
            sleeping,
            _observer: observer,
            _workspace_nc: workspace_nc,
            cached_battery: Cell::new((now - Duration::from_secs(60), false)),
            cached_covered: RefCell::new((now - Duration::from_secs(60), HashSet::new())),
        }
    }

    pub fn take_layers_changed(&mut self) -> bool {
        false
    }

    pub fn background_owner(&self) -> io::Result<Option<String>> {
        Ok(None)
    }

    pub fn covered(&self, name: &str) -> bool {
        let now = Instant::now();
        let mut cache = self.cached_covered.borrow_mut();
        if now.duration_since(cache.0) >= Duration::from_millis(250) {
            cache.1 = query_covered_outputs();
            cache.0 = now;
        }
        cache.1.contains(name)
    }

    pub fn on_battery(&self) -> bool {
        let now = Instant::now();
        let (ts, val) = self.cached_battery.get();
        if now.duration_since(ts) < Duration::from_secs(2) {
            return val;
        }
        let next = query_on_battery();
        self.cached_battery.set((now, next));
        next
    }

    pub fn suspended(&self) -> bool {
        self.sleeping.load(Ordering::Relaxed)
    }
}

impl Drop for Policy {
    fn drop(&mut self) {
        if let (Some(obs), Some(nc)) = (self._observer.as_ref(), self._workspace_nc.as_ref()) {
            // SAFETY: `obs` was registered on `nc` in `Policy::new()`.
            unsafe {
                nc.removeObserver(obs);
            }
        }
    }
}

fn cf_str(s: &std::ffi::CStr) -> CFStringRef {
    // SAFETY: `s` is a valid NUL-terminated UTF-8 string.
    unsafe { CFStringCreateWithCString(std::ptr::null(), s.as_ptr(), K_CF_STRING_ENCODING_UTF8) }
}

fn dict_i32(dict: CFDictionaryRef, key: CFStringRef) -> Option<i32> {
    // SAFETY: `dict` and `key` are valid CoreFoundation references for this call.
    unsafe {
        let v = CFDictionaryGetValue(dict, key);
        if v.is_null() {
            return None;
        }
        let mut out = 0i32;
        CFNumberGetValue(v, K_CF_NUMBER_SINT32_TYPE, (&mut out as *mut i32).cast()).then_some(out)
    }
}

fn dict_f64(dict: CFDictionaryRef, key: CFStringRef) -> Option<f64> {
    // SAFETY: `dict` and `key` are valid CoreFoundation references for this call.
    unsafe {
        let v = CFDictionaryGetValue(dict, key);
        if v.is_null() {
            return None;
        }
        let mut out = 0f64;
        CFNumberGetValue(v, K_CF_NUMBER_FLOAT64_TYPE, (&mut out as *mut f64).cast()).then_some(out)
    }
}

fn query_covered_outputs() -> HashSet<String> {
    let mut covered = HashSet::new();
    let Some(mtm) = MainThreadMarker::new() else {
        return covered;
    };
    let screens = NSScreen::screens(mtm);
    if screens.is_empty() {
        return covered;
    }

    // Collect screen frames in CoreGraphics top-left coordinates alongside display names.
    let primary_h = screens
        .firstObject()
        .map(|s| s.frame().size.height)
        .unwrap_or(0.0);
    let mut outputs: Vec<(String, CGRect)> = Vec::with_capacity(screens.len());
    for i in 0..screens.len() {
        let s = screens.objectAtIndex(i);
        let f: NSRect = s.frame();
        let cg_y = primary_h - (f.origin.y + f.size.height);
        let desc = s.deviceDescription();
        let key = ns_string!("NSScreenNumber");
        // SAFETY: `NSScreenNumber` in `deviceDescription` is an `NSNumber` display ID.
        let id: u32 = unsafe {
            let num: *const objc2_foundation::NSNumber = msg_send![&*desc, objectForKey: key];
            if num.is_null() {
                i as u32
            } else {
                (*num).unsignedIntValue()
            }
        };
        outputs.push((
            format!("display-{id}"),
            CGRect {
                x: f.origin.x,
                y: cg_y,
                width: f.size.width,
                height: f.size.height,
            },
        ));
    }

    // SAFETY: CoreGraphics returns a retained CFArray or NULL.
    let list = unsafe {
        CGWindowListCopyWindowInfo(
            K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS,
            K_CG_NULL_WINDOW_ID,
        )
    };
    if list.is_null() {
        return covered;
    }

    let k_layer = cf_str(c"kCGWindowLayer");
    let k_pid = cf_str(c"kCGWindowOwnerPID");
    let k_alpha = cf_str(c"kCGWindowAlpha");
    let k_bounds = cf_str(c"kCGWindowBounds");
    let self_pid = std::process::id() as i32;

    // SAFETY: `list` and key CFStrings are non-null CoreFoundation objects released below.
    unsafe {
        let count = CFArrayGetCount(list);
        for idx in 0..count {
            let dict = CFArrayGetValueAtIndex(list, idx);
            if dict.is_null() {
                continue;
            }
            if dict_i32(dict, k_pid) == Some(self_pid) {
                continue;
            }
            let layer = dict_i32(dict, k_layer).unwrap_or(0);
            if !(0..=25).contains(&layer) {
                continue;
            }
            let alpha = dict_f64(dict, k_alpha).unwrap_or(1.0);
            if alpha <= 0.05 {
                continue;
            }
            let bounds_dict = CFDictionaryGetValue(dict, k_bounds);
            if bounds_dict.is_null() {
                continue;
            }
            let mut wr = CGRect::default();
            if !CGRectMakeWithDictionaryRepresentation(bounds_dict, &mut wr) {
                continue;
            }
            for (name, sr) in &outputs {
                if covers_screen(wr, *sr) {
                    covered.insert(name.clone());
                }
            }
        }
        for cf in [k_layer, k_pid, k_alpha, k_bounds] {
            if !cf.is_null() {
                CFRelease(cf);
            }
        }
        CFRelease(list);
    }

    covered
}

fn covers_screen(win: CGRect, scr: CGRect) -> bool {
    if scr.width <= 0.0 || scr.height <= 0.0 {
        return false;
    }
    let ix1 = win.x.max(scr.x);
    let iy1 = win.y.max(scr.y);
    let ix2 = (win.x + win.width).min(scr.x + scr.width);
    let iy2 = (win.y + win.height).min(scr.y + scr.height);
    let iw = (ix2 - ix1).max(0.0);
    let ih = (iy2 - iy1).max(0.0);
    (iw * ih) >= (scr.width * scr.height * 0.98)
}

fn query_on_battery() -> bool {
    // SAFETY: `IOPSCopyPowerSourcesInfo` and `IOPSCopyPowerSourcesList` return
    // retained CoreFoundation objects that we release before returning.
    unsafe {
        let blob = IOPSCopyPowerSourcesInfo();
        if blob.is_null() {
            return false;
        }
        let sources = IOPSCopyPowerSourcesList(blob);
        if sources.is_null() {
            CFRelease(blob);
            return false;
        }
        let k_state = cf_str(c"Power Source State");
        let v_battery = cf_str(c"Battery Power");
        let mut on_battery = false;

        let count = CFArrayGetCount(sources);
        for i in 0..count {
            let ps = CFArrayGetValueAtIndex(sources, i);
            let desc = IOPSGetPowerSourceDescription(blob, ps);
            if desc.is_null() {
                continue;
            }
            let state = CFDictionaryGetValue(desc, k_state);
            if !state.is_null() && !v_battery.is_null() && CFStringCompare(state, v_battery, 0) == 0
            {
                on_battery = true;
                break;
            }
        }

        if !k_state.is_null() {
            CFRelease(k_state);
        }
        if !v_battery.is_null() {
            CFRelease(v_battery);
        }
        CFRelease(sources);
        CFRelease(blob);
        on_battery
    }
}
