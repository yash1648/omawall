use anyhow::Result;
#[cfg(any(target_os = "linux", test))]
use anyhow::{Context, ensure};
#[cfg(any(target_os = "linux", test))]
use std::collections::BTreeMap;
#[cfg(target_os = "linux")]
use std::{
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[cfg(any(target_os = "linux", test))]
fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| *name == key)?
        .1
        .split_whitespace()
        .next()
}

#[cfg(any(target_os = "linux", test))]
fn number(text: &str, key: &str) -> Option<u64> {
    field(text, key)?.parse().ok()
}

#[cfg(any(target_os = "linux", test))]
fn stat(text: &str) -> Result<(u64, u64)> {
    // comm can contain spaces and closing parentheses. Fields after it start at 3.
    let fields: Vec<_> = text
        .rsplit_once(')')
        .context("invalid proc stat")?
        .1
        .split_whitespace()
        .collect();
    ensure!(fields.len() >= 20 && fields[0] != "Z", "daemon unavailable");
    Ok((
        fields[19].parse()?,
        fields[11].parse::<u64>()? + fields[12].parse::<u64>()?,
    ))
}

#[cfg(target_os = "linux")]
fn switches(root: &Path) -> Result<BTreeMap<String, (u64, u64)>> {
    let mut tasks = BTreeMap::new();
    for task in fs::read_dir(root.join("task"))? {
        let task = task?;
        // Worker threads can exit between enumeration and reading status.
        if let Ok(s) = fs::read_to_string(task.path().join("status"))
            && let (Some(v), Some(i)) = (
                number(&s, "voluntary_ctxt_switches"),
                number(&s, "nonvoluntary_ctxt_switches"),
            )
        {
            tasks.insert(task.file_name().to_string_lossy().into_owned(), (v, i));
        }
    }
    ensure!(!tasks.is_empty(), "no readable daemon threads");
    Ok(tasks)
}

#[cfg(any(target_os = "linux", test))]
#[derive(Default)]
struct Gpu {
    engines: BTreeMap<(String, String), u64>,
    vram: BTreeMap<String, u64>,
}

#[cfg(any(target_os = "linux", test))]
impl Gpu {
    fn add(&mut self, info: &str) {
        let Some(id) = field(info, "drm-client-id") else {
            return;
        };
        let client = format!("{}:{id}", field(info, "drm-pdev").unwrap_or("amdgpu"));
        // Duplicated file descriptors share counters and memory accounting.
        let vram = |key: &str| {
            let mut parts = info
                .lines()
                .find_map(|line| line.strip_prefix(key))?
                .split_whitespace();
            let n = parts.next()?.parse::<u64>().ok()?;
            match parts.next() {
                Some("GiB") => n.checked_mul(1 << 20),
                Some("MiB") => n.checked_mul(1024),
                Some("KiB") => Some(n),
                None | Some("B") => Some(n.div_ceil(1024)),
                _ => None,
            }
        };
        if let Some(kib) = vram("drm-resident-vram:").or_else(|| vram("drm-memory-vram:")) {
            self.vram.insert(client.clone(), kib);
        }
        for (key, value) in info.lines().filter_map(|line| line.split_once(':')) {
            if let Some(engine) = key.strip_prefix("drm-engine-")
                && let Some(ns) = value
                    .trim()
                    .strip_suffix(" ns")
                    .and_then(|n| n.parse().ok())
            {
                self.engines.insert((client.clone(), engine.to_owned()), ns);
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn read(root: &Path, nodes: &[PathBuf]) -> Self {
        let mut gpu = Self::default();
        for fd in fs::read_dir(root.join("fd"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if fs::read_link(fd.path()).is_ok_and(|node| nodes.contains(&node))
                && let Ok(info) = fs::read_to_string(root.join("fdinfo").join(fd.file_name()))
            {
                gpu.add(&info);
            }
        }
        gpu
    }

    fn deltas(&self, before: &Self) -> BTreeMap<&str, u64> {
        let mut totals = BTreeMap::new();
        for (key, ns) in &self.engines {
            if let Some(start) = before.engines.get(key) {
                *totals.entry(key.1.as_str()).or_default() += ns.saturating_sub(*start);
            }
        }
        totals
    }
}

#[cfg(target_os = "linux")]
fn read(path: &Path) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_owned())
}

#[cfg(target_os = "linux")]
fn runtime(device: &Path) -> String {
    read(&device.join("power/runtime_status")).unwrap_or_else(|| "n/a".into())
}

#[cfg(target_os = "linux")]
fn watts(device: &Path) -> Option<f64> {
    if runtime(device) != "active" {
        return None;
    }
    let hwmon = fs::read_dir(device.join("hwmon"))
        .ok()?
        .next()?
        .ok()?
        .path();
    let power =
        read(&hwmon.join("power1_average")).or_else(|| read(&hwmon.join("power1_input")))?;
    Some(power.parse::<f64>().ok()? / 1e6)
}

#[cfg(target_os = "linux")]
fn kib(value: Option<u64>) -> String {
    value.map_or_else(|| "n/a".into(), |n| format!("{n} KiB"))
}

/// Sample the daemon from the CLI, without opening a GPU device.
#[cfg(target_os = "linux")]
pub fn sample(pid: u32, seconds: u64) -> Result<String> {
    ensure!(seconds > 0, "sample duration must be positive");
    let root = PathBuf::from(format!("/proc/{pid}"));
    // SAFETY: geteuid takes no arguments; sysconf accepts this POSIX selector.
    let (uid, hz) = unsafe { (libc::geteuid(), libc::sysconf(libc::_SC_CLK_TCK)) };
    ensure!(hz > 0, "unknown clock tick rate");
    let check = || -> Result<(u64, u64)> {
        let status = fs::read_to_string(root.join("status"))?;
        ensure!(
            number(&status, "Uid") == Some(uid.into()),
            "daemon belongs to another user"
        );
        stat(&fs::read_to_string(root.join("stat"))?)
    };
    let (birth, _) = check()?;
    let mut amd = Vec::new();
    let mut nodes = Vec::new();
    let mut discrete = Vec::new();
    for entry in fs::read_dir("/sys/bus/pci/devices")
        .into_iter()
        .flatten()
        .flatten()
    {
        let device = entry.path();
        if !read(&device.join("class")).is_some_and(|c| c.starts_with("0x03")) {
            continue;
        }
        match read(&device.join("vendor")).as_deref() {
            Some("0x10de") => discrete.push((device.clone(), runtime(&device))),
            Some("0x1002") => {
                for node in fs::read_dir(device.join("drm"))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    nodes.push(Path::new("/dev/dri").join(node.file_name()));
                }
                amd.push(device);
            }
            _ => {}
        }
    }
    let initial = switches(&root)?;
    let gpu0 = Gpu::read(&root, &nodes);
    let (_, ticks) = check()?;
    let start = Instant::now();
    std::thread::sleep(Duration::from_secs(seconds));
    let (_, end) = check()?;
    let elapsed = start.elapsed().as_secs_f64();
    let gpu = Gpu::read(&root, &nodes);
    let (mut voluntary, mut involuntary) = (0, 0);
    for (tid, (v, i)) in switches(&root)? {
        let (v0, i0) = initial.get(&tid).copied().unwrap_or_default();
        voluntary += v.saturating_sub(v0);
        involuntary += i.saturating_sub(i0);
    }
    let memory = fs::read_to_string(root.join("smaps_rollup")).context("reading daemon memory")?;
    let heap = fs::read_to_string(root.join("smaps"))
        .ok()
        .and_then(|s| number(s.split_once("[heap]\n")?.1, "Rss"));
    ensure!(check()?.0 == birth, "daemon PID changed during sampling");
    let cpu = end.saturating_sub(ticks) as f64 * 100.0 / hz as f64 / elapsed;
    let mut out = format!(
        "pid={pid} sample={elapsed:.3}s CPU={cpu:.2}% (one core)\nRSS={} PSS={} heap RSS={}\ncontext switches: voluntary={voluntary} involuntary={involuntary}\n",
        kib(number(&memory, "Rss")),
        kib(number(&memory, "Pss")),
        kib(heap)
    );
    write!(
        out,
        "DRM VRAM={} engines:",
        kib((!gpu.vram.is_empty()).then(|| gpu.vram.values().sum()))
    )?;
    let deltas = gpu.deltas(&gpu0);
    if deltas.is_empty() {
        out.push_str(" n/a");
    }
    for (engine, ns) in deltas {
        write!(out, " {engine}={:.2}%", ns as f64 / 1e7 / elapsed)?;
    }
    for device in amd {
        if let Some(w) = watts(&device) {
            write!(out, "\nAMD GPU (device): {w:.2} W")?;
        }
    }
    for (device, before) in discrete {
        write!(
            out,
            "\ndGPU {} runtime: {before} -> {}",
            device.display(),
            runtime(&device)
        )?;
    }
    Ok(out)
}

/// Process sampling is Linux-only (`/proc` and `/sys/bus/pci/devices`).
#[cfg(not(target_os = "linux"))]
pub fn sample(_pid: u32, _seconds: u64) -> Result<String> {
    anyhow::bail!("process sampling is only supported on Linux")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_with_tricky_name() -> Result<()> {
        assert_eq!(
            stat("1 (a ) b) S 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22")?,
            (22, 29)
        );
        Ok(())
    }

    #[test]
    fn unique_clients_only() {
        let mut before = Gpu::default();
        let mut after = Gpu::default();
        for id in [1, 1, 2] {
            before.add(&format!("drm-client-id: {id}\ndrm-engine-gfx: 10 ns"));
            after.add(&format!(
                "drm-client-id: {id}\ndrm-engine-gfx: 30 ns\ndrm-memory-vram: 16 KiB"
            ));
        }
        assert_eq!(after.deltas(&before)["gfx"], 40);
        after.add("drm-client-id: 3\ndrm-resident-vram: 2 MiB");
        assert_eq!(after.vram.values().sum::<u64>(), 2080);
    }
}
