use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    io::{Read, Write},
    net::Shutdown,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    time::Duration,
};

fn runtime_root() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        if let Some(dir) = env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            return Ok(dir);
        }
        if let Some(dir) = env::var_os("TMPDIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            return Ok(dir);
        }
        return Ok(PathBuf::from(env::var_os("HOME").context("HOME unset")?)
            .join("Library/Application Support"));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let root = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR unset")?);
        ensure!(root.is_absolute(), "invalid runtime directory");
        Ok(root)
    }
}

fn path() -> Result<PathBuf> {
    let root = runtime_root()?;
    let dir = root.join("omawall");
    for p in [&root, &dir] {
        if p == &dir && !p.try_exists()? {
            fs::DirBuilder::new().mode(0o700).create(p)?
        }
        let m = p.symlink_metadata()?;
        // SAFETY: geteuid has no preconditions.
        ensure!(
            m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o077 == 0,
            "insecure directory: {}",
            p.display()
        );
    }
    Ok(dir.join("control"))
}

pub struct Server {
    pub listener: UnixListener,
    path: PathBuf,
    _lock: fs::File,
}

impl Server {
    pub fn bind() -> Result<Self> {
        let path = path()?;
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))?;
        lock.try_lock().context("omawall already running")?;
        if let Ok(m) = path.symlink_metadata() {
            ensure!(m.file_type().is_socket(), "control path occupied");
            fs::remove_file(&path)?
        }
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            path,
            _lock: lock,
        })
    }

    pub fn handle(&self, run: impl FnOnce(Vec<String>) -> Result<String>) -> Result<()> {
        let (mut peer, _) = self.listener.accept()?;
        peer.set_read_timeout(Some(Duration::from_millis(150)))?;
        peer.set_write_timeout(Some(Duration::from_millis(150)))?;
        let result = read(&mut peer, 8192)
            .and_then(|s| Ok(serde_json::from_str(&s)?))
            .and_then(run);
        let msg = result.unwrap_or_else(|e| format!("ERROR {e:#}"));
        peer.write_all(msg.as_bytes())?;
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn read(peer: &mut UnixStream, limit: u64) -> Result<String> {
    let mut s = String::new();
    peer.take(limit + 1).read_to_string(&mut s)?;
    ensure!(s.len() <= limit as usize, "message too long");
    Ok(s)
}

pub fn call(args: &[String]) -> Result<String> {
    let mut peer = UnixStream::connect(path()?).context("cannot contact omawall")?;
    peer.set_read_timeout(Some(Duration::from_secs(8)))?;
    peer.set_write_timeout(Some(Duration::from_secs(1)))?;
    peer.write_all(&serde_json::to_vec(args)?)?;
    peer.shutdown(Shutdown::Write)?;
    let reply = read(&mut peer, 65536)?;
    ensure!(!reply.is_empty() && !reply.starts_with("ERROR "), "{reply}");
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_request() {
        let (mut a, mut b) = UnixStream::pair().unwrap();
        a.write_all(b"12345").unwrap();
        assert!(read(&mut b, 4).is_err());
    }
}
