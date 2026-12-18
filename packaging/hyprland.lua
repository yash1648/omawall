-- Use instead of the systemd user service.
hl.on("hyprland.start", function()
    hl.exec_cmd("omawall run")
end)
