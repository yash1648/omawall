#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::{Server, call};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Server, call};
