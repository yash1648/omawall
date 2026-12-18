//! Opt-in audio output thread.
//!
//! A dedicated thread owns one OS audio stream (PulseAudio/pipewire-pulse on
//! Linux, waveOut on Windows, AudioQueue on macOS) and plays S16/stereo/48 kHz
//! chunks produced by the decoder. The thread never touches FFmpeg or GL
//! state, and every failure is contained here: video playback continues
//! regardless.
//!
//! Sync model: chunks carry the source-timeline PTS stamped by the decoder.
//! The engine publishes the currently presented video PTS (`position`); the
//! thread drops chunks that end >120 ms behind it, inserts bounded silence
//! when ahead, and otherwise plays. At non-1.0 speeds this keeps rough
//! position sync at the cost of chop (documented limitation).
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

#[cfg(target_os = "linux")]
mod pulse;
#[cfg(target_os = "windows")]
mod waveout {
    pub(crate) fn run(shared: std::sync::Arc<super::Shared>) {
        shared.fail();
    }
}
#[cfg(target_os = "macos")]
mod coreaudio {
    pub(crate) fn run(shared: std::sync::Arc<super::Shared>) {
        shared.fail();
    }
}

/// Bytes per second of S16 stereo 48 kHz audio.
pub const BYTES_PER_SEC: usize = 48_000 * 4;
/// Queue bound (~2.7 s). Beyond this the decoder drops audio frames; the
/// video path is never slowed by audio backpressure.
pub const MAX_QUEUE_BYTES: usize = 1_048_576;

pub struct Chunk {
    pub pts: Duration,
    pub data: Vec<u8>,
}
impl Chunk {
    pub fn duration(&self) -> Duration {
        Duration::from_secs_f64(self.data.len() as f64 / BYTES_PER_SEC as f64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plan {
    Play,
    Drop,
    Silence(Duration),
}

/// Decide what to do with the head chunk given the video position (same
/// source timeline). Pure function, unit-tested below.
pub fn plan(chunk_pts: Duration, chunk_dur: Duration, position: Duration) -> Plan {
    let end = chunk_pts + chunk_dur;
    if end + Duration::from_millis(120) < position {
        Plan::Drop
    } else if chunk_pts > position + Duration::from_millis(120) {
        Plan::Silence((chunk_pts - position).min(Duration::from_millis(100)))
    } else {
        Plan::Play
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum WaitEvent {
    Stop,
    PauseFlush,
    Chunk(Duration, Duration, Duration),
}

struct Inner {
    queue: VecDeque<Chunk>,
    bytes: usize,
    paused: bool,
    shutdown: bool,
    failed: bool,
    position: Duration,
}

pub struct Shared {
    inner: Mutex<Inner>,
    cv: Condvar,
}

impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                queue: VecDeque::new(),
                bytes: 0,
                paused: false,
                shutdown: false,
                failed: false,
                position: Duration::ZERO,
            }),
            cv: Condvar::new(),
        })
    }
    /// Queue a chunk unless the bound is reached. Returns false when dropped.
    pub fn push(&self, chunk: Chunk) -> bool {
        let mut g = self.inner.lock().unwrap();
        if g.bytes + chunk.data.len() > MAX_QUEUE_BYTES {
            return false;
        }
        g.bytes += chunk.data.len();
        g.queue.push_back(chunk);
        self.cv.notify_one();
        true
    }
    pub fn set_paused(&self, paused: bool) {
        self.inner.lock().unwrap().paused = paused;
        self.cv.notify_all();
    }
    pub fn set_position(&self, position: Duration) {
        self.inner.lock().unwrap().position = position;
        self.cv.notify_all();
    }
    pub fn stop(&self) {
        self.inner.lock().unwrap().shutdown = true;
        self.cv.notify_all();
    }
    pub fn is_shutdown(&self) -> bool {
        self.inner.lock().unwrap().shutdown
    }
    pub fn fail(&self) {
        self.inner.lock().unwrap().failed = true;
        self.cv.notify_all();
    }
    pub(crate) fn is_failed(&self) -> bool {
        self.inner.lock().unwrap().failed
    }
    pub fn clear(&self) {
        let mut g = self.inner.lock().unwrap();
        g.queue.clear();
        g.bytes = 0;
    }
    pub fn bytes(&self) -> usize {
        self.inner.lock().unwrap().bytes
    }
    pub fn state(&self) -> &'static str {
        let g = self.inner.lock().unwrap();
        if g.failed {
            "error"
        } else if g.paused {
            "paused"
        } else {
            "on"
        }
    }
    pub(crate) fn wait_event(&self, was_paused: bool) -> WaitEvent {
        // Returns PauseFlush on transition into pause, Chunk when unpaused with
        // queued audio, or Stop on shutdown/failure.
        let mut g = self.inner.lock().unwrap();
        loop {
            if g.shutdown || g.failed {
                return WaitEvent::Stop;
            }
            if g.paused && !was_paused {
                return WaitEvent::PauseFlush;
            }
            if !g.paused
                && let Some(c) = g.queue.front()
            {
                return WaitEvent::Chunk(c.pts, c.duration(), g.position);
            }
            g = self.cv.wait(g).unwrap();
        }
    }
    pub(crate) fn pop(&self) {
        let mut g = self.inner.lock().unwrap();
        if let Some(c) = g.queue.pop_front() {
            g.bytes = g.bytes.saturating_sub(c.data.len());
        }
    }
    /// Copy of the head chunk's bytes (chunks are ~20-50 ms, so this is cheap
    /// and keeps the lock hold-free while writing to the server).
    pub(crate) fn head_data(&self) -> Option<Vec<u8>> {
        self.inner
            .lock()
            .unwrap()
            .queue
            .front()
            .map(|c| c.data.clone())
    }
}

pub fn spawn(shared: Arc<Shared>) -> std::thread::JoinHandle<()> {
    #[cfg(target_os = "linux")]
    return std::thread::spawn(move || pulse::run(shared));
    #[cfg(target_os = "windows")]
    return std::thread::spawn(move || waveout::run(shared));
    #[cfg(target_os = "macos")]
    return std::thread::spawn(move || coreaudio::run(shared));
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    std::thread::spawn(move || shared.fail())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn plan_drops_behind_and_silences_ahead() {
        // In sync window: play.
        assert_eq!(plan(ms(1000), ms(40), ms(1020)), Plan::Play);
        // Chunk entirely more than 120 ms behind the video position: drop.
        assert_eq!(plan(ms(0), ms(40), ms(1000)), Plan::Drop);
        // Just past the grace window behind: still plays (no drop).
        assert_eq!(plan(ms(800), ms(40), ms(900)), Plan::Play);
        // Ahead: bounded silence steps of at most 100 ms.
        assert_eq!(plan(ms(2000), ms(40), ms(1000)), Plan::Silence(ms(100)));
        assert_eq!(plan(ms(1150), ms(40), ms(1000)), Plan::Silence(ms(100)));
        assert_eq!(plan(ms(1120), ms(40), ms(1000)), Plan::Play);
    }

    #[test]
    fn queue_bound_drops_when_full() {
        let s = Shared::new();
        let big = Chunk {
            pts: Duration::ZERO,
            data: vec![0u8; MAX_QUEUE_BYTES / 2],
        };
        assert!(s.push(Chunk {
            pts: Duration::ZERO,
            data: big.data.clone(),
        }));
        assert!(s.push(big));
        assert!(!s.push(Chunk {
            pts: Duration::ZERO,
            data: vec![0u8; 4096],
        }));
    }

    #[test]
    fn chunk_duration_matches_format() {
        let c = Chunk {
            pts: Duration::ZERO,
            data: vec![0u8; BYTES_PER_SEC],
        };
        assert_eq!(c.duration(), Duration::from_secs(1));
    }

    #[test]
    fn wait_event_flushes_on_pause_and_stops() {
        let s = Shared::new();
        s.set_paused(true);
        assert_eq!(s.wait_event(false), WaitEvent::PauseFlush);
        s.set_paused(false);
        s.push(Chunk {
            pts: ms(10),
            data: vec![0u8; BYTES_PER_SEC / 10],
        });
        assert_eq!(s.wait_event(true), WaitEvent::Chunk(ms(10), ms(100), ms(0)));
        s.stop();
        assert_eq!(s.wait_event(false), WaitEvent::Stop);
    }
}
