#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::{Server, call};

#[cfg(windows)]
mod windows {
    compile_error!("Windows IPC backend not yet merged");
}
#[cfg(windows)]
pub use windows::*;
