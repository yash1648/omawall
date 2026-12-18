use crate::{config, ipc};
use anyhow::{Result, bail};
use std::{
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    process::Command,
};

const UNIT_TEMPLATE: &str = include_str!("../../../packaging/omawall.service");

fn unit_path_in(config_home: &Path) -> PathBuf {
    config_home.join("systemd/user/omawall.service")
}

fn user_unit_path() -> Result<PathBuf> {
    Ok(unit_path_in(&config::xdg("XDG_CONFIG_HOME", ".config")?))
}

fn systemctl_user(args: &[&str]) -> std::process::Output {
    Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .unwrap_or_else(|e| {
            // Missing systemctl binary: synthesize a failed output so callers
            // degrade to guidance instead of a hard spawn error.
            std::process::Output {
                status: std::process::ExitStatus::from_raw(1 << 8),
                stdout: Vec::new(),
                stderr: e.to_string().into_bytes(),
            }
        })
}

fn write_unit_if_absent(path: &Path, template: &str) -> Result<bool> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, template)?;
    Ok(true)
}

/// Install the user unit from the embedded template unless one already
/// exists (user or system). Returns the user unit path when one is in play.
fn ensure_user_unit() -> Result<Option<PathBuf>> {
    let path = user_unit_path()?;
    if path.exists() {
        return Ok(Some(path));
    }
    if systemctl_user(&["cat", "omawall.service"]).status.success() {
        return Ok(None); // system-installed unit (Arch package) is enough
    }
    write_unit_if_absent(&path, UNIT_TEMPLATE)?;
    Ok(Some(path))
}

pub fn enable() -> Result<String> {
    let path = ensure_user_unit()?;
    // Needed for a just-written unit; harmless when already loaded. Failure
    // here (e.g. no user manager) surfaces properly at enable below.
    let _ = systemctl_user(&["daemon-reload"]);
    // Already running (e.g. started by hand)? Enable only — starting a
    // second foreground instance would just collide with the single-instance
    // lock and restart-loop. It takes over cleanly at next login.
    let already_running = ipc::call(&["pid".into()]).is_ok();
    let out = if already_running {
        systemctl_user(&["enable", "omawall.service"])
    } else {
        systemctl_user(&["enable", "--now", "omawall.service"])
    };
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let at = path
            .as_ref()
            .map(|p| format!(" (unit: {})", p.display()))
            .unwrap_or_default();
        bail!(
            "systemctl enable failed{at}: {detail} — is a systemd user manager running? \
             Alternatively add `exec-once = omawall run` to your Hyprland config."
        );
    }
    let at = match &path {
        Some(p) => format!(" ({})", p.display()),
        None => String::new(),
    };
    Ok(if already_running {
        format!(
            "autostart enabled via systemd user service{at} (engine already running; the service takes over at next login)"
        )
    } else {
        format!("autostart enabled via systemd user service{at}")
    })
}

pub fn disable() -> Result<String> {
    let out = systemctl_user(&["disable", "--now", "omawall.service"]);
    if out.status.success() {
        Ok("autostart disabled (unit kept; re-enable with `omawall autostart enable`)".into())
    } else {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("systemctl disable failed: {detail}")
    }
}

pub fn status() -> String {
    let path = user_unit_path().ok();
    let user_unit = path.as_ref().is_some_and(|p| p.exists());
    let installed = if user_unit {
        "yes (user unit)"
    } else if systemctl_user(&["cat", "omawall.service"]).status.success() {
        "yes (system unit)"
    } else {
        "no"
    };
    let word = |args: &[&str]| {
        let out = systemctl_user(args);
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if text.is_empty() {
            "unknown".to_string()
        } else {
            text
        }
    };
    format!(
        "installed={installed} enabled={} active={}",
        word(&["is-enabled", "omawall.service"]),
        word(&["is-active", "omawall.service"])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_unit_helpers() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("omawall-unit-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = unit_path_in(&dir);
        assert!(path.ends_with("systemd/user/omawall.service"));

        // Creates the unit when missing and embeds the expected command.
        assert!(write_unit_if_absent(&path, UNIT_TEMPLATE)?);
        let body = std::fs::read_to_string(&path)?;
        assert!(body.contains("After=graphical-session.target"));
        assert!(body.contains("ExecStart="));
        assert!(body.contains("omawall run"));
        assert!(body.contains("WantedBy=graphical-session.target"));
        assert!(body.contains("Restart=on-failure"));

        // Preserves existing user customizations on repeat runs.
        std::fs::write(&path, "# custom\n")?;
        assert!(!write_unit_if_absent(&path, UNIT_TEMPLATE)?);
        assert_eq!(std::fs::read_to_string(&path)?, "# custom\n");

        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
