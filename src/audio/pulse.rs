use super::{BYTES_PER_SEC, Plan, Shared, WaitEvent, plan};
use std::{ffi::c_void, sync::Arc};

const PA_SAMPLE_S16LE: u32 = 3;
const PA_STREAM_PLAYBACK: i32 = 1;
const RATE: u32 = 48_000;

#[repr(C)]
struct PaSampleSpec {
    format: u32,
    rate: u32,
    channels: u8,
}

type PaSimple = c_void;
#[link(name = "pulse-simple")]
unsafe extern "C" {
    fn pa_simple_new(
        server: *const i8,
        name: *const i8,
        dir: i32,
        dev: *const i8,
        stream_name: *const i8,
        ss: *const PaSampleSpec,
        map: *const c_void,
        attr: *const c_void,
        error: *mut i32,
    ) -> *mut PaSimple;
    fn pa_simple_write(s: *mut PaSimple, data: *const c_void, bytes: usize, error: *mut i32)
    -> i32;
    fn pa_simple_flush(s: *mut PaSimple, error: *mut i32) -> i32;
    fn pa_simple_free(s: *mut PaSimple);
}

pub(crate) fn run(shared: Arc<Shared>) {
    let spec = PaSampleSpec {
        format: PA_SAMPLE_S16LE,
        rate: RATE,
        channels: 2,
    };
    // SAFETY: all pointer args are null or point at the stack sample spec,
    // which outlives the call. The returned stream is owned by this thread.
    let stream = unsafe {
        pa_simple_new(
            std::ptr::null(),
            c"omawall".as_ptr(),
            PA_STREAM_PLAYBACK,
            std::ptr::null(),
            c"wallpaper".as_ptr(),
            &spec,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if stream.is_null() {
        shared.fail();
        return;
    }
    let mut was_paused = false;
    'outer: loop {
        let (pts, dur, position) = match shared.wait_event(was_paused) {
            WaitEvent::Stop => break,
            WaitEvent::PauseFlush => {
                was_paused = true;
                // Discard whatever the server still holds so pause is prompt.
                // SAFETY: stream is live and exclusively owned by this thread.
                unsafe {
                    pa_simple_flush(stream, std::ptr::null_mut());
                }
                continue;
            }
            WaitEvent::Chunk(pts, dur, position) => {
                was_paused = false;
                (pts, dur, position)
            }
        };
        match plan(pts, dur, position) {
            Plan::Drop => shared.pop(),
            Plan::Silence(gap) => {
                let silence = vec![0u8; (gap.as_secs_f64() * BYTES_PER_SEC as f64) as usize];
                if !write_all(stream, &silence, &shared) {
                    if !shared.is_shutdown() {
                        shared.fail();
                    }
                    break 'outer;
                }
            }
            Plan::Play => {
                let Some(data) = shared.head_data() else {
                    continue;
                };
                if !write_all(stream, &data, &shared) {
                    if !shared.is_shutdown() {
                        shared.fail();
                    }
                    break 'outer;
                }
                shared.pop();
            }
        }
        if shared.is_failed() {
            break;
        }
    }
    // SAFETY: stream is live and exclusively owned by this thread.
    unsafe {
        pa_simple_free(stream);
    }
}

fn write_all(stream: *mut PaSimple, data: &[u8], shared: &Shared) -> bool {
    // pa_simple_write blocks until every requested byte is consumed. Write
    // in small slices and re-check shutdown between them so a stalled
    // server (e.g. no sink) cannot wedge the thread beyond one slice; the
    // caller decides error vs shutdown-abort.
    // SAFETY: stream is live and owned by the calling (audio) thread; each
    // slice outlives its blocking write call.
    unsafe {
        for slice in data.chunks(8192) {
            if shared.is_shutdown() {
                return false;
            }
            if pa_simple_write(
                stream,
                slice.as_ptr().cast(),
                slice.len(),
                std::ptr::null_mut(),
            ) < 0
            {
                return false;
            }
        }
        true
    }
}
