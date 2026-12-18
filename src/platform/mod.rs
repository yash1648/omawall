/// HDR transfer of the current/resulting source, when it is HDR at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HdrKind {
    Pq,
    Hlg,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct OutputTimings {
    pub presented: u64,
    pub discarded: u64,
    pub interval_us: u64,
}

#[derive(Clone, Debug)]
pub struct OutputInfo {
    pub id: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub powered: bool,
    pub ready: bool,
    pub timings: Option<OutputTimings>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WakeEvents {
    pub quit: bool,
    pub ipc: bool,
}

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "linux")]
pub use linux::{
    Display, GlContext, GlWindow, IS_GLES, Policy, Signals, autostart, autostart_cmd,
    doctor_display, ensure_gpu_env, extra_candidate_dirs, handoff, proc_address, reclaim_memory,
    theme_background_path, wait_pid_gone,
};

#[cfg(target_os = "windows")]
pub mod windows;
#[cfg(target_os = "windows")]
pub use windows::{
    Display, GlContext, GlWindow, IS_GLES, Policy, Signals, autostart, autostart_cmd,
    doctor_display, ensure_gpu_env, extra_candidate_dirs, handoff, proc_address, reclaim_memory,
    theme_background_path, wait_pid_gone,
};

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
pub use macos::{
    Display, GlContext, GlWindow, IS_GLES, Policy, Signals, autostart, autostart_cmd,
    doctor_display, ensure_gpu_env, extra_candidate_dirs, handoff, proc_address, reclaim_memory,
    theme_background_path, wait_pid_gone,
};
