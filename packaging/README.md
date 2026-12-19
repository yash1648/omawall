<div align="center">

# 📦 Packaging

**Reversible by design. Nothing here enables a service, starts the engine, or edits your configuration.**

*This directory covers **Linux and Arch Linux** packaging (`PKGBUILD`, checkout-link scripts, systemd user unit, `.desktop` entry, and Hyprland/Omarchy hooks). **Windows and macOS** use the `v0.3.0` release archives or source build instructions in [INSTALLATION.md](../INSTALLATION.md).*

</div>

---

## Contents

| File | Purpose |
|---|---|
| `PKGBUILD` | Arch package: `omawall`, `omawall.service` (user unit, disabled by default), examples under `/usr/share/omawall/examples/` |
| `install.sh` / `uninstall.sh` | Checkout-link installer — symlinks the release binary, refuses to overwrite or remove anything that isn't its own link |
| `omawall.service` | Foreground `omawall run` user unit with restart-on-failure |
| `theme-set` | Omarchy theme-switch hook: forwards `omawall theme` to a running engine |
| `omawall.desktop` + `icons/omawall.svg` | Launcher entry (with Pause/Resume/Stop actions) and icon; installed without overwriting existing files |
| `hyprland.conf` · `hyprland.lua` | Autostart snippets matching each Hyprland config format — pick **one**, or use the service |

## Quick reference

```sh
# Checkout-link install (from the repository root, after cargo build --release --locked)
packaging/install.sh                        # link ~/.local/bin/omawall → target/release/omawall
packaging/uninstall.sh                      # same PREFIX/DESTDIR if you customized them

# Arch package (builds locally from this checkout — nothing is uploaded)
cd packaging && makepkg -si                 # install
sudo pacman -Rns omawall                    # remove
```

- Both scripts accept an absolute `PREFIX` (default `~/.local`) and a staging root `DESTDIR`; removal needs the **same** values
- The link method leaves the checkout in place — the binary is rebuilt in situ, so keep the tree where it is
- The systemd unit needs `WAYLAND_DISPLAY` and a `PATH` containing `omawall` in the user-manager environment; the link installer copies the unit template to `$XDG_CONFIG_HOME/systemd/user/omawall.service` (disabled, preserved if modified) and `omawall autostart enable` installs/enables it on demand for any install method
- For the theme hook, place `theme-set` at `~/.config/omarchy/hooks/theme-set.d/omawall` **only if that name is unused**

## Before uninstalling

1. Undo only what you added: Hyprland snippet, theme hook, or `systemctl --user disable omawall`
2. Stop the engine — `omawall restore` if you handed off, else `omawall stop`
3. Remove via your install method (table above)

No script removes your config (`~/.config/omawall/`), wallpapers, or any file it didn't create.
