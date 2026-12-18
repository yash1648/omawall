# Optional installation

Choose one method. Neither starts Omawall or edits your configuration.

* **Checkout link:** From the repository root, run `cargo build --release --locked`
  and then `packaging/install.sh`. This links `~/.local/bin/omawall` to the
  release binary. Keep the checkout in place; rebuilding replaces the binary.
  Run `packaging/uninstall.sh` from the same checkout to remove only that link.
  Both scripts accept an absolute `PREFIX` (default `~/.local`) and a staging
  root `DESTDIR`. Use the same values for removal.
* **Arch package:** Run `makepkg` inside `packaging/` with the local source
  tree present. Use your package manager for installation and removal.
  The package supplies a disabled user unit and examples under
  `/usr/share/omawall/examples/`.

For autostart, choose **one** Hyprland snippet matching your configuration
format or the systemd user unit. The unit needs `WAYLAND_DISPLAY` and a
`PATH` containing `omawall` in the user manager environment. With the link
method the unit is only a template in this directory.

To follow Omarchy theme changes, use `theme-set` as a separate hook named
`~/.config/omarchy/hooks/theme-set.d/omawall` if that name is unused.
It sends `omawall theme` to an already running engine.

Before uninstalling, undo only the snippets or hook you added, disable the
unit if you enabled it, and stop Omawall. No script removes user data.
