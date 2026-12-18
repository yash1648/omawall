use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
    sync::Mutex,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_BROKEN_PIPE, ERROR_IO_INCOMPLETE,
        ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_READ,
        GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    },
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_OVERLAPPED, FlushFileBuffers, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
        ReadFile, WriteFile,
    },
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_WAIT, SetNamedPipeHandleState,
            WaitNamedPipeW,
        },
        Threading::{CreateEventW, CreateMutexW, ResetEvent, SetEvent, WaitForSingleObject},
    },
};

const MAX_REQ_BYTES: usize = 8192;
const MAX_RESP_BYTES: usize = 65536;
const IO_TIMEOUT_MS: u32 = 150;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn user_tag() -> String {
    let raw = env::var("USERNAME").unwrap_or_else(|_| "default".into());
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "default".into()
    } else {
        clean
    }
}

fn pipe_name() -> String {
    format!("\\\\.\\pipe\\omawall-{}", user_tag())
}

fn mutex_name() -> String {
    format!("Local\\omawall-{}-lock", user_tag())
}

struct OwnedHandle(HANDLE);

// SAFETY: Win32 HANDLEs for pipes, events, and mutexes are thread-safe OS kernel
// handles whose ownership can move across threads and be closed once via CloseHandle.
unsafe impl Send for OwnedHandle {}
// SAFETY: Shared references only pass the handle value to synchronized Win32 APIs.
unsafe impl Sync for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: self.0 is a valid owned Win32 handle.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

struct ConnectState {
    ov: OVERLAPPED,
    pending: bool,
}

// SAFETY: OVERLAPPED is only accessed while holding the ConnectState Mutex.
unsafe impl Send for ConnectState {}

pub struct Server {
    pipe: OwnedHandle,
    wake_event: OwnedHandle,
    io_event: OwnedHandle,
    _lock: OwnedHandle,
    connect: Mutex<ConnectState>,
}

impl Server {
    pub fn bind() -> Result<Self> {
        let mname = to_wide(&mutex_name());
        // SAFETY: mname is NUL-terminated UTF-16; initial owner requested.
        let lock_raw = unsafe { CreateMutexW(null_mut(), 1, mname.as_ptr()) };
        ensure!(!lock_raw.is_null(), "CreateMutexW failed");
        let lock = OwnedHandle(lock_raw);
        // SAFETY: GetLastError reads thread-local error code from CreateMutexW.
        ensure!(
            unsafe { GetLastError() } != ERROR_ALREADY_EXISTS,
            "omawall already running"
        );

        let pname = to_wide(&pipe_name());
        // SAFETY: pname is NUL-terminated UTF-16; parameters define a user-local
        // message-mode duplex pipe rejecting remote clients.
        let pipe_raw = unsafe {
            CreateNamedPipeW(
                pname.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                MAX_RESP_BYTES as u32,
                MAX_REQ_BYTES as u32,
                0,
                null_mut(),
            )
        };
        ensure!(pipe_raw != INVALID_HANDLE_VALUE, "CreateNamedPipeW failed");
        let pipe = OwnedHandle(pipe_raw);

        // SAFETY: manual-reset, initially unsignaled anonymous Win32 events.
        let wake_raw = unsafe { CreateEventW(null_mut(), 1, 0, null()) };
        ensure!(!wake_raw.is_null(), "CreateEventW wake failed");
        let wake_event = OwnedHandle(wake_raw);

        // SAFETY: manual-reset, initially unsignaled anonymous Win32 event.
        let io_raw = unsafe { CreateEventW(null_mut(), 1, 0, null()) };
        ensure!(!io_raw.is_null(), "CreateEventW io failed");
        let io_event = OwnedHandle(io_raw);

        let mut connect = ConnectState {
            // SAFETY: OVERLAPPED is POD and zero-initialized before setting hEvent.
            ov: unsafe { std::mem::zeroed() },
            pending: false,
        };
        arm_connect(pipe.0, wake_event.0, &mut connect)?;

        Ok(Self {
            pipe,
            wake_event,
            io_event,
            _lock: lock,
            connect: Mutex::new(connect),
        })
    }

    pub fn event_handle(&self) -> HANDLE {
        self.wake_event.0
    }

    pub fn handle(&self, run: impl FnOnce(Vec<String>) -> Result<String>) -> Result<()> {
        let mut state = self.connect.lock().unwrap();
        if state.pending {
            let mut transferred = 0u32;
            // SAFETY: pipe.0 and state.ov are live; non-blocking poll (bWait = 0).
            let ok = unsafe { GetOverlappedResult(self.pipe.0, &state.ov, &mut transferred, 0) };
            if ok == 0 {
                // SAFETY: GetLastError reads thread-local error from GetOverlappedResult.
                let err = unsafe { GetLastError() };
                if err == ERROR_IO_INCOMPLETE {
                    return Ok(());
                }
                // SAFETY: wake_event.0 is a valid event handle.
                unsafe {
                    ResetEvent(self.wake_event.0);
                }
                let _ = unsafe { DisconnectNamedPipe(self.pipe.0) };
                arm_connect(self.pipe.0, self.wake_event.0, &mut state)?;
                bail!("ConnectNamedPipe failed: {err}");
            }
            state.pending = false;
        }

        let res = read_message_overlapped(self.pipe.0, self.io_event.0, MAX_REQ_BYTES)
            .and_then(|s| Ok(serde_json::from_str(&s)?))
            .and_then(run);
        let msg = res.unwrap_or_else(|e| format!("ERROR {e:#}"));
        let write_res = write_overlapped(self.pipe.0, self.io_event.0, msg.as_bytes());
        // SAFETY: pipe.0 is connected; flush and disconnect before re-arming accept.
        unsafe {
            let _ = FlushFileBuffers(self.pipe.0);
            let _ = DisconnectNamedPipe(self.pipe.0);
            ResetEvent(self.wake_event.0);
        }
        arm_connect(self.pipe.0, self.wake_event.0, &mut state)?;
        write_res
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // SAFETY: pipe.0 is a valid named pipe handle; cancel any pending overlapped I/O.
        unsafe {
            CancelIoEx(self.pipe.0, null());
            DisconnectNamedPipe(self.pipe.0);
        }
    }
}

fn arm_connect(pipe: HANDLE, wake_event: HANDLE, state: &mut ConnectState) -> Result<()> {
    // SAFETY: OVERLAPPED is POD and zeroed before setting hEvent.
    state.ov = unsafe { std::mem::zeroed() };
    state.ov.hEvent = wake_event;
    // SAFETY: wake_event is a valid event; pipe is an overlapped named pipe handle.
    unsafe {
        ResetEvent(wake_event);
    }
    // SAFETY: state.ov outlives the ConnectNamedPipe call and stays pinned in Mutex<ConnectState>.
    let ok = unsafe { ConnectNamedPipe(pipe, &mut state.ov) };
    if ok != 0 {
        state.pending = false;
        // SAFETY: wake_event is a valid event handle.
        unsafe {
            SetEvent(wake_event);
        }
        return Ok(());
    }
    // SAFETY: GetLastError reads thread-local error from ConnectNamedPipe.
    let err = unsafe { GetLastError() };
    match err {
        ERROR_IO_PENDING => {
            state.pending = true;
            Ok(())
        }
        ERROR_PIPE_CONNECTED => {
            state.pending = false;
            // SAFETY: wake_event is a valid event handle.
            unsafe {
                SetEvent(wake_event);
            }
            Ok(())
        }
        _ => bail!("ConnectNamedPipe failed: {err}"),
    }
}

fn wait_overlapped(pipe: HANDLE, ov: &mut OVERLAPPED, io_event: HANDLE) -> Result<u32> {
    // SAFETY: io_event is a valid manual-reset event handle.
    let wait = unsafe { WaitForSingleObject(io_event, IO_TIMEOUT_MS) };
    if wait != WAIT_OBJECT_0 {
        // SAFETY: cancel pending I/O before returning so `ov` is not written after drop.
        unsafe {
            CancelIoEx(pipe, ov);
            let mut dummy = 0u32;
            GetOverlappedResult(pipe, ov, &mut dummy, 1);
        }
        bail!("pipe I/O timed out");
    }
    let mut transferred = 0u32;
    // SAFETY: wait succeeded; pipe and ov are live.
    let ok = unsafe { GetOverlappedResult(pipe, ov, &mut transferred, 0) };
    if ok == 0 {
        // SAFETY: GetLastError reads error from GetOverlappedResult.
        let err = unsafe { GetLastError() };
        if err == ERROR_MORE_DATA {
            bail!("message too long");
        }
        bail!("pipe overlapped I/O failed: {err}");
    }
    Ok(transferred)
}

fn read_message_overlapped(pipe: HANDLE, io_event: HANDLE, limit: usize) -> Result<String> {
    let mut buf = vec![0u8; limit + 1];
    // SAFETY: OVERLAPPED is POD and zeroed before setting hEvent.
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = io_event;
    // SAFETY: io_event is a valid event; buf has capacity limit + 1.
    unsafe {
        ResetEvent(io_event);
    }
    let mut read = 0u32;
    // SAFETY: buf and ov are live until wait_overlapped completes or cancels.
    let ok = unsafe { ReadFile(pipe, buf.as_mut_ptr(), buf.len() as u32, &mut read, &mut ov) };
    let n = if ok != 0 {
        read as usize
    } else {
        // SAFETY: GetLastError reads error from ReadFile.
        let err = unsafe { GetLastError() };
        if err == ERROR_IO_PENDING {
            wait_overlapped(pipe, &mut ov, io_event)? as usize
        } else if err == ERROR_MORE_DATA {
            bail!("message too long");
        } else {
            bail!("ReadFile failed: {err}");
        }
    };
    ensure!(n <= limit, "message too long");
    Ok(String::from_utf8(buf[..n].to_vec())?)
}

fn write_overlapped(pipe: HANDLE, io_event: HANDLE, data: &[u8]) -> Result<()> {
    // SAFETY: OVERLAPPED is POD and zeroed before setting hEvent.
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = io_event;
    // SAFETY: io_event is a valid event handle.
    unsafe {
        ResetEvent(io_event);
    }
    let mut written = 0u32;
    // SAFETY: data and ov remain live until wait_overlapped completes or cancels.
    let ok = unsafe {
        WriteFile(
            pipe,
            data.as_ptr(),
            data.len() as u32,
            &mut written,
            &mut ov,
        )
    };
    if ok != 0 {
        return Ok(());
    }
    // SAFETY: GetLastError reads error from WriteFile.
    let err = unsafe { GetLastError() };
    if err == ERROR_IO_PENDING {
        let _ = wait_overlapped(pipe, &mut ov, io_event)?;
        Ok(())
    } else {
        bail!("WriteFile failed: {err}");
    }
}

pub fn call(args: &[String]) -> Result<String> {
    let pname = to_wide(&pipe_name());
    let mut handle = INVALID_HANDLE_VALUE;
    for attempt in 0..2 {
        // SAFETY: pname is NUL-terminated UTF-16.
        handle = unsafe {
            CreateFileW(
                pname.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null_mut(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            break;
        }
        // SAFETY: GetLastError reads error from CreateFileW.
        let err = unsafe { GetLastError() };
        if attempt == 0 && err == ERROR_PIPE_BUSY {
            // SAFETY: pname is NUL-terminated UTF-16; wait up to 2s for server.
            unsafe {
                WaitNamedPipeW(pname.as_ptr(), 2000);
            }
            continue;
        }
        bail!("cannot contact omawall");
    }
    let pipe = OwnedHandle(handle);

    let mode = PIPE_READMODE_MESSAGE;
    // SAFETY: pipe.0 is an open named pipe handle; mode is on the stack.
    ensure!(
        unsafe { SetNamedPipeHandleState(pipe.0, &mode, null_mut(), null_mut()) } != 0,
        "SetNamedPipeHandleState failed"
    );

    let payload = serde_json::to_vec(args)?;
    ensure!(payload.len() <= MAX_REQ_BYTES, "message too long");
    let mut written = 0u32;
    // SAFETY: pipe.0 is open; payload is a valid byte slice.
    ensure!(
        unsafe {
            WriteFile(
                pipe.0,
                payload.as_ptr(),
                payload.len() as u32,
                &mut written,
                null_mut(),
            )
        } != 0,
        "WriteFile failed"
    );

    let mut buf = vec![0u8; MAX_RESP_BYTES + 1];
    let mut read = 0u32;
    // SAFETY: pipe.0 is open; buf is a valid writable buffer.
    let ok = unsafe {
        ReadFile(
            pipe.0,
            buf.as_mut_ptr(),
            buf.len() as u32,
            &mut read,
            null_mut(),
        )
    };
    if ok == 0 {
        // SAFETY: GetLastError reads error from ReadFile.
        let err = unsafe { GetLastError() };
        if err == ERROR_MORE_DATA {
            bail!("message too long");
        }
        if err != ERROR_BROKEN_PIPE || read == 0 {
            bail!("ReadFile failed: {err}");
        }
    }
    let n = read as usize;
    ensure!(n <= MAX_RESP_BYTES, "message too long");
    let reply = String::from_utf8(buf[..n].to_vec()).context("invalid UTF-8 reply")?;
    ensure!(!reply.is_empty() && !reply.starts_with("ERROR "), "{reply}");
    Ok(reply)
}
