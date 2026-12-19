use super::{BYTES_PER_SEC, Plan, Shared, WaitEvent, plan};
use std::{
    ptr::{null, null_mut},
    sync::Arc,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Media::{
        Audio::{
            CALLBACK_EVENT, HWAVEOUT, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR,
            WHDR_DONE, waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset,
            waveOutUnprepareHeader, waveOutWrite,
        },
        MMSYSERR_NOERROR,
    },
    System::Threading::{CreateEventW, WaitForSingleObject},
};

const RATE: u32 = 48_000;
const SLOTS: usize = 4;
const SLICE_BYTES: usize = 8192;

#[repr(C)]
struct Slot {
    hdr: WAVEHDR,
    buf: Vec<u8>,
    in_flight: bool,
}

impl Slot {
    fn new() -> Self {
        Self {
            // SAFETY: WAVEHDR is POD and initialized before waveOutPrepareHeader.
            hdr: unsafe { std::mem::zeroed() },
            buf: Vec::with_capacity(SLICE_BYTES),
            in_flight: false,
        }
    }

    fn retire(&mut self, hwo: HWAVEOUT, event: HANDLE, shared: &Shared) -> bool {
        if !self.in_flight {
            return true;
        }
        loop {
            // SAFETY: reading dwFlags from our own WAVEHDR while waveOut updates it atomically;
            // Slot is #[repr(C)] with hdr first, so dwFlags is 4-byte aligned.
            let flags = unsafe { std::ptr::read_volatile(std::ptr::addr_of!(self.hdr.dwFlags)) };
            if flags & WHDR_DONE != 0 {
                break;
            }
            if shared.is_shutdown() {
                return false;
            }
            // SAFETY: event is a valid Win32 event handle passed to waveOutOpen.
            unsafe {
                WaitForSingleObject(event, 50);
            }
        }
        // SAFETY: hwo is open and self.hdr was prepared with waveOutPrepareHeader.
        unsafe {
            waveOutUnprepareHeader(hwo, &mut self.hdr, std::mem::size_of::<WAVEHDR>() as u32);
        }
        self.in_flight = false;
        true
    }
}

struct WaveDevice {
    hwo: HWAVEOUT,
    event: HANDLE,
    slots: Vec<Slot>,
    next: usize,
}

impl WaveDevice {
    fn open() -> Option<Self> {
        // SAFETY: auto-reset, initially unsignaled anonymous Win32 event.
        let event = unsafe { CreateEventW(null_mut(), 0, 0, null()) };
        if event.is_null() {
            return None;
        }
        let fmt = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: BYTES_PER_SEC as u32,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut hwo: HWAVEOUT = null_mut();
        // SAFETY: fmt is valid stack WAVEFORMATEX; event is a valid HANDLE for CALLBACK_EVENT.
        let rc = unsafe {
            waveOutOpen(
                &mut hwo,
                WAVE_MAPPER,
                &fmt,
                event as usize,
                0,
                CALLBACK_EVENT,
            )
        };
        if rc != MMSYSERR_NOERROR || hwo.is_null() {
            // SAFETY: event is a valid owned handle.
            unsafe {
                CloseHandle(event);
            }
            return None;
        }
        let slots = (0..SLOTS).map(|_| Slot::new()).collect();
        Some(Self {
            hwo,
            event,
            slots,
            next: 0,
        })
    }

    fn flush(&mut self) {
        // SAFETY: hwo is an open HWAVEOUT; waveOutReset marks all queued buffers WHDR_DONE.
        unsafe {
            waveOutReset(self.hwo);
        }
        for slot in &mut self.slots {
            if slot.in_flight {
                // SAFETY: slot.hdr was prepared and waveOutReset completed all buffers.
                unsafe {
                    waveOutUnprepareHeader(
                        self.hwo,
                        &mut slot.hdr,
                        std::mem::size_of::<WAVEHDR>() as u32,
                    );
                }
                slot.in_flight = false;
            }
        }
    }

    fn write_all(&mut self, data: &[u8], shared: &Shared) -> bool {
        for slice in data.chunks(SLICE_BYTES) {
            if shared.is_shutdown() {
                return false;
            }
            let idx = self.next;
            self.next = (self.next + 1) % self.slots.len();
            let slot = &mut self.slots[idx];
            if !slot.retire(self.hwo, self.event, shared) {
                return false;
            }
            slot.buf.clear();
            slot.buf.extend_from_slice(slice);
            // SAFETY: WAVEHDR is POD; re-zeroed before filling lpData and dwBufferLength.
            slot.hdr = unsafe { std::mem::zeroed() };
            slot.hdr.lpData = slot.buf.as_mut_ptr().cast();
            slot.hdr.dwBufferLength = slot.buf.len() as u32;

            let hdr_size = std::mem::size_of::<WAVEHDR>() as u32;
            // SAFETY: hwo is open; slot lives in fixed-length self.slots on the heap and outlives waveOutWrite.
            let rc = unsafe { waveOutPrepareHeader(self.hwo, &mut slot.hdr, hdr_size) };
            if rc != MMSYSERR_NOERROR {
                return false;
            }
            // SAFETY: slot.hdr was just prepared for hwo.
            let rc = unsafe { waveOutWrite(self.hwo, &mut slot.hdr, hdr_size) };
            if rc != MMSYSERR_NOERROR {
                // SAFETY: undo prepare on write failure.
                unsafe {
                    waveOutUnprepareHeader(self.hwo, &mut slot.hdr, hdr_size);
                }
                return false;
            }
            slot.in_flight = true;
        }
        true
    }
}

impl Drop for WaveDevice {
    fn drop(&mut self) {
        self.flush();
        // SAFETY: all buffers were reset and unprepared; hwo and event are valid owned handles.
        unsafe {
            waveOutClose(self.hwo);
            CloseHandle(self.event);
        }
    }
}

pub(crate) fn run(shared: Arc<Shared>) {
    let Some(mut dev) = WaveDevice::open() else {
        shared.fail();
        return;
    };

    let mut was_paused = false;
    'outer: loop {
        let (pts, dur, position) = match shared.wait_event(was_paused) {
            WaitEvent::Stop => break,
            WaitEvent::PauseFlush => {
                was_paused = true;
                dev.flush();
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
                if !dev.write_all(&silence, &shared) {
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
                if !dev.write_all(&data, &shared) {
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
}
