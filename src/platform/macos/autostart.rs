use crate::ipc;
use anyhow::{Context, Result, bail};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

const LABEL: &str = "com.omawall.daemon";

fn plist_path_in(home: &Path) -> PathBuf {
    home.join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist"))
}

fn user_plist_path() -> Result<PathBuf> {
    let home = env::var_os("HOME").context("HOME is not set")?;
    Ok(plist_path_in(Path::new(&home)))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn render_plist(exe: &Path) -> String {
    let exe = xml_escape(&exe.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>run</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>ProcessType</key>
  <string>Background</string>
</dict>
</plist>
"#
    )
}

fn write_plist_if_absent(path: &Path, body: &str) -> Result<bool> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, body)?;
    Ok(true)
}

fn uid() -> u32 {
    // SAFETY: getuid() has no preconditions and always succeeds.
    unsafe { libc::getuid() }
}

fn launchctl(args: &[&str]) -> std::io::Result<std::process::Output> {
    Command::new("launchctl").args(args).output()
}

pub fn enable() -> Result<String> {
    let path = user_plist_path()?;
    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("omawall"));
    let body = render_plist(&exe);
    write_plist_if_absent(&path, &body)?;

    let already_running = ipc::call(&["pid".into()]).is_ok();
    if already_running {
        return Ok(format!(
            "autostart enabled via LaunchAgent ({}) (engine already running; launchd takes over at next login)",
            path.display()
        ));
    }

    let domain = format!("gui/{}", uid());
    let path_str = path.to_string_lossy();
    let out = launchctl(&["bootstrap", &domain, &path_str])?;
    if !out.status.success() {
        let fallback = launchctl(&["load", "-w", &path_str])?;
        if !fallback.status.success() {
            let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
            bail!("launchctl bootstrap failed ({}): {detail}", path.display());
        }
    }
    Ok(format!(
        "autostart enabled via LaunchAgent ({})",
        path.display()
    ))
}

pub fn disable() -> Result<String> {
    let path = user_plist_path()?;
    let domain_target = format!("gui/{}/{LABEL}", uid());
    let out = launchctl(&["bootout", &domain_target])?;
    if !out.status.success() && path.exists() {
        let path_str = path.to_string_lossy();
        let fallback = launchctl(&["unload", "-w", &path_str])?;
        if !fallback.status.success() {
            let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
            bail!("launchctl bootout failed: {detail}");
        }
    }
    Ok("autostart disabled (plist kept; re-enable with `omawall autostart enable`)".into())
}

pub fn status() -> String {
    let path = user_plist_path().ok();
    let installed = if path.as_ref().is_some_and(|p| p.exists()) {
        "yes (LaunchAgent)"
    } else {
        "no"
    };
    let domain_target = format!("gui/{}/{LABEL}", uid());
    let active = launchctl(&["print", &domain_target])
        .map(|o| {
            if o.status.success() {
                "active"
            } else {
                "inactive"
            }
        })
        .unwrap_or("unknown");
    format!("installed={installed} active={active}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_plist_helpers() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("omawall-plist-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = plist_path_in(&dir);
        assert!(path.ends_with("Library/LaunchAgents/com.omawall.daemon.plist"));

        let body = render_plist(Path::new("/usr/local/bin/omawall"));
        assert!(write_plist_if_absent(&path, &body)?);
        let saved = std::fs::read_to_string(&path)?;
        assert!(saved.contains("com.omawall.daemon"));
        assert!(saved.contains("<string>/usr/local/bin/omawall</string>"));
        assert!(saved.contains("<string>run</string>"));
        assert!(saved.contains("<key>RunAtLoad</key>"));

        std::fs::write(&path, "<!-- custom -->\n")?;
        assert!(!write_plist_if_absent(&path, &body)?);
        assert_eq!(std::fs::read_to_string(&path)?, "<!-- custom -->\n");

        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
