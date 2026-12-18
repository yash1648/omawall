use super::{BYTES_PER_SEC, Plan, Shared, WaitEvent, plan};
use std::{
    ffi::c_void,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

const RATE: f64 = 48_000.0;
const K_AUDIO_FORMAT_LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
// kLinearPCMFormatFlagIsSignedInteger (4) | kLinearPCMFormatFlagIsPacked (8)
const K_LINEAR_PCM_FORMAT_FLAGS_S16: u32 = 12;
const BUFFER_BYTES: u32 = 16_384;
const BUFFER_COUNT: usize = 4;

type AudioQueueRef = *mut c_void;
type OSStatus = i32;

#[repr(C)]
struct AudioStreamBasicDescription {
    m_sample_rate: f64,
    m_format_id: u32,
    m_format_flags: u32,
    m_bytes_per_packet: u32,
    m_frames_per_packet: u32,
    m_bytes_per_frame: u32,
    m_channels_per_frame: u32,
    m_bits_per_channel: u32,
    m_reserved: u32,
}

#[repr(C)]
struct AudioQueueBuffer {
    m_audio_data_bytes_capacity: u32,
    m_audio_data: *mut c_void,
    m_audio_data_byte_size: u32,
    m_user_data: *mut c_void,
    m_packet_description_capacity: u32,
    m_packet_descriptions: *mut c_void,
    m_packet_description_count: u32,
}

type AudioQueueBufferRef = *mut AudioQueueBuffer;
type AudioQueueOutputCallback =
    unsafe extern "C" fn(user_data: *mut c_void, aq: AudioQueueRef, buf: AudioQueueBufferRef);

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioQueueNewOutput(
        format: *const AudioStreamBasicDescription,
        callback_proc: AudioQueueOutputCallback,
        user_data: *mut c_void,
        callback_run_loop: *const c_void,
        callback_run_loop_mode: *const c_void,
        flags: u32,
        out_aq: *mut AudioQueueRef,
    ) -> OSStatus;
    fn AudioQueueAllocateBuffer(
        aq: AudioQueueRef,
        buffer_byte_size: u32,
        out_buffer: *mut AudioQueueBufferRef,
    ) -> OSStatus;
    fn AudioQueueEnqueueBuffer(
        aq: AudioQueueRef,
        buffer: AudioQueueBufferRef,
        num_packet_descs: u32,
        packet_descs: *const c_void,
    ) -> OSStatus;
    fn AudioQueueStart(aq: AudioQueueRef, start_time: *const c_void) -> OSStatus;
    fn AudioQueueStop(aq: AudioQueueRef, immediate: u8) -> OSStatus;
    fn AudioQueueDispose(aq: AudioQueueRef, immediate: u8) -> OSStatus;
}

struct BufPtr(AudioQueueBufferRef);
// SAFETY: `AudioQueueBufferRef` is owned by the `AudioQueueRef` and only passed
// between CoreAudio's callback thread and the audio playback thread while the
// queue is alive.
unsafe impl Send for BufPtr {}

struct Pool {
    free: Mutex<Vec<BufPtr>>,
    cv: Condvar,
}

unsafe extern "C" fn output_callback(
    user_data: *mut c_void,
    _aq: AudioQueueRef,
    buf: AudioQueueBufferRef,
) {
    if user_data.is_null() || buf.is_null() {
        return;
    }
    // SAFETY: `user_data` points to `Pool` which outlives `AudioQueueDispose(aq, 1)`.
    let pool = unsafe { &*(user_data as *const Pool) };
    pool.free.lock().unwrap().push(BufPtr(buf));
    pool.cv.notify_one();
}

pub(crate) fn run(shared: Arc<Shared>) {
    let asbd = AudioStreamBasicDescription {
        m_sample_rate: RATE,
        m_format_id: K_AUDIO_FORMAT_LINEAR_PCM,
        m_format_flags: K_LINEAR_PCM_FORMAT_FLAGS_S16,
        m_bytes_per_packet: 4,
        m_frames_per_packet: 1,
        m_bytes_per_frame: 4,
        m_channels_per_frame: 2,
        m_bits_per_channel: 16,
        m_reserved: 0,
    };

    let pool = Arc::new(Pool {
        free: Mutex::new(Vec::with_capacity(BUFFER_COUNT)),
        cv: Condvar::new(),
    });

    let mut queue: AudioQueueRef = std::ptr::null_mut();
    let pool_ptr = Arc::as_ptr(&pool) as *mut c_void;
    // SAFETY: `asbd` and `queue` are valid stack locals; `pool` outlives `AudioQueueDispose`.
    let status = unsafe {
        AudioQueueNewOutput(
            &asbd,
            output_callback,
            pool_ptr,
            std::ptr::null(),
            std::ptr::null(),
            0,
            &mut queue,
        )
    };
    if status != 0 || queue.is_null() {
        shared.fail();
        return;
    }

    for _ in 0..BUFFER_COUNT {
        let mut buf: AudioQueueBufferRef = std::ptr::null_mut();
        // SAFETY: `queue` is a live `AudioQueueRef`.
        if unsafe { AudioQueueAllocateBuffer(queue, BUFFER_BYTES, &mut buf) } != 0 || buf.is_null()
        {
            // SAFETY: `queue` is live; dispose cleans up any already-allocated buffers.
            unsafe {
                AudioQueueDispose(queue, 1);
            }
            shared.fail();
            return;
        }
        pool.free.lock().unwrap().push(BufPtr(buf));
    }

    // SAFETY: `queue` is live and ready to start.
    if unsafe { AudioQueueStart(queue, std::ptr::null()) } != 0 {
        // SAFETY: `queue` is live.
        unsafe {
            AudioQueueDispose(queue, 1);
        }
        shared.fail();
        return;
    }

    let mut was_paused = false;
    'outer: loop {
        let (pts, dur, position) = match shared.wait_event(was_paused) {
            WaitEvent::Stop => break,
            WaitEvent::PauseFlush => {
                was_paused = true;
                // SAFETY: `queue` is live; immediate stop discards queued buffers.
                unsafe {
                    AudioQueueStop(queue, 1);
                }
                continue;
            }
            WaitEvent::Chunk(pts, dur, position) => {
                if was_paused {
                    // SAFETY: `queue` is live; restart after pause flush.
                    if unsafe { AudioQueueStart(queue, std::ptr::null()) } != 0 {
                        shared.fail();
                        break;
                    }
                    was_paused = false;
                }
                (pts, dur, position)
            }
        };

        match plan(pts, dur, position) {
            Plan::Drop => shared.pop(),
            Plan::Silence(gap) => {
                let silence = vec![0u8; (gap.as_secs_f64() * BYTES_PER_SEC as f64) as usize];
                if !enqueue_all(queue, &pool, &silence, &shared) {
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
                if !enqueue_all(queue, &pool, &data, &shared) {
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

    // SAFETY: Stop and dispose synchronously before `pool` is dropped so no
    // callback can run after `pool` is freed.
    unsafe {
        AudioQueueStop(queue, 1);
        AudioQueueDispose(queue, 1);
    }
}

fn enqueue_all(queue: AudioQueueRef, pool: &Pool, data: &[u8], shared: &Shared) -> bool {
    for slice in data.chunks(BUFFER_BYTES as usize) {
        let buf = loop {
            if shared.is_shutdown() {
                return false;
            }
            let mut g = pool.free.lock().unwrap();
            if let Some(b) = g.pop() {
                break b.0;
            }
            let (ng, _) = pool.cv.wait_timeout(g, Duration::from_millis(20)).unwrap();
            drop(ng);
        };

        // SAFETY: `buf` was returned to `pool` by `AudioQueue` and is exclusively
        // ours until `AudioQueueEnqueueBuffer`; `slice.len() <= BUFFER_BYTES`.
        let status = unsafe {
            let b = &mut *buf;
            let len = slice.len().min(b.m_audio_data_bytes_capacity as usize);
            std::ptr::copy_nonoverlapping(slice.as_ptr(), b.m_audio_data.cast::<u8>(), len);
            b.m_audio_data_byte_size = len as u32;
            AudioQueueEnqueueBuffer(queue, buf, 0, std::ptr::null())
        };
        if status != 0 {
            return false;
        }
    }
    true
}
