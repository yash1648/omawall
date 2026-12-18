#!/usr/bin/env bash
# Test orchestration only. No FFmpeg process runs during measurements.
set -euo pipefail
cd "$(dirname "$0")/.."
seconds=${SECONDS_PER_CASE:-10}
bin=$PWD/target/release/omawall
[[ -x $bin ]] || { echo "Build with cargo build --release first"; exit 1; }
mkdir -p target
dir=$(mktemp -d "$PWD/target/bench.XXXXXX")
echo "Logs and generated media: $dir"
cd "$dir"
unset HYPRLAND_INSTANCE_SIGNATURE DISPLAY SWAYSOCK WAYLAND_DISPLAY
export XDG_RUNTIME_DIR="$dir/run" XDG_CONFIG_HOME="$dir/config"
mkdir -m 700 run config config/omawall
for mode in 1920x1080:30 1920x1080:60 1920x1080:120 3840x2160:30; do
    ffmpeg -nostdin -v error -f lavfi -i "testsrc2=size=${mode%:*}:rate=${mode#*:}" \
        -t 3 -c:v libx264 -threads 3 -preset veryfast -pix_fmt yuv420p \
        -colorspace bt709 -color_trc bt709 -color_primaries bt709 "./$mode.mp4" ||
        { echo "Failed to create $mode"; exit 1; }
done
ffmpeg -nostdin -v error -i ./1920x1080:30.mp4 -frames:v 1 test.png
printf 'xwayland disable\noutput HEADLESS-1 mode 1920x1080@144Hz\n' > sway.conf
export WLR_BACKENDS=headless WLR_RENDERER=gles2 WLR_HEADLESS_OUTPUTS=1
export WLR_RENDER_DRM_DEVICE=${AMD_NODE:?Set AMD_NODE to the verified AMD render node}
[[ $(cat "/sys/class/drm/${AMD_NODE##*/}/device/vendor") == 0x1002 ]]
export __EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json
sway -c "$dir/sway.conf" >sway.log 2>&1 &
compositor=$!
cleanup(){
    if [[ -n ${daemon:-} ]]; then
        "$bin" stop || kill "$daemon" || :
        wait "$daemon" || :
    fi
    kill "$compositor" || :
    wait "$compositor" || :
}
trap cleanup EXIT
for i in {1..100}; do
    for socket in run/wayland-*; do
        if [[ -S $socket ]]; then export WAYLAND_DISPLAY=${socket##*/}; break 2; fi
    done
    sleep 0.05
done
[[ -n ${WAYLAND_DISPLAY:-} ]]
export SWAYSOCK="$dir/run/sway-ipc.$UID.$compositor.sock"
[[ -S $SWAYSOCK ]]
"$bin" run >daemon.log 2>&1 &
daemon=$!
for i in {1..100}; do
    [[ -S run/omawall/control ]] && break
    sleep 0.05
done
[[ $("$bin" pid) == "$daemon" ]]
measure(){
    echo "== $1 =="
    sleep 1
    "$bin" benchmark "${2:-$seconds}"
}
{
    measure idle
    for file in test.png *.mp4; do
        "$bin" set "$file"
        measure "$file"
    done
    "$bin" set 1920x1080:30.mp4
    measure "30 FPS soak" "${SOAK_SECONDS:-60}"
    "$bin" pause
    measure paused
    "$bin" resume
    swaymsg -s "$SWAYSOCK" output HEADLESS-1 power off
    measure DPMS-off
    swaymsg -s "$SWAYSOCK" output HEADLESS-1 power on
    "$bin" profile ultra-saver
    measure ultra-saver
    echo 'hardware_acceleration=false' >config/omawall/config.toml
    "$bin" reload
    "$bin" set 1920x1080:30.mp4
    measure software
    echo 'hardware_acceleration=true' >config/omawall/config.toml
    "$bin" reload
    swaymsg -s "$SWAYSOCK" create_output
    "$bin" set 1920x1080:30.mp4
    measure two-outputs
} | tee results.txt
! grep -q 'error=' results.txt
