#!/bin/sh
# Build a self-contained Omawall.app and compressed .dmg on macOS.
# Bundles non-system FFmpeg/Homebrew dylibs into Contents/Frameworks, rewrites
# install names to @executable_path/../Frameworks/, ad-hoc signs, and verifies
# with otool -L that no /opt/homebrew or /usr/local paths remain.
#
# Usage: packaging/macos/make-dmg.sh <binary_path> <version> <out_dmg>
set -eu

if [ "$#" -ne 3 ]; then
    echo "Usage: $0 <binary_path> <version> <out_dmg>" >&2
    exit 2
fi

BIN_PATH=$1
VERSION=$2
OUT_DMG=$3

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT INT TERM

APP="$WORK/dmg-root/Omawall.app"
MACOS_DIR="$APP/Contents/MacOS"
FW_DIR="$APP/Contents/Frameworks"
mkdir -p "$MACOS_DIR" "$FW_DIR" "$APP/Contents/Resources"

cp "$BIN_PATH" "$MACOS_DIR/omawall"
chmod 0755 "$MACOS_DIR/omawall"
[ -f LICENSE ] && cp LICENSE "$APP/Contents/Resources/LICENSE"
[ -f THIRD_PARTY_LICENSES.md ] && cp THIRD_PARTY_LICENSES.md "$APP/Contents/Resources/THIRD_PARTY_LICENSES.md"

# Collect and bundle all non-system dylibs recursively.
QUEUE="$WORK/queue.txt"
SEEN="$WORK/seen.txt"
touch "$QUEUE" "$SEEN"

list_deps() {
    otool -L "$1" | tail -n +2 | awk '{print $1}' | while IFS= read -r dep; do
        case "$dep" in
            /System/*|/usr/lib/*|@executable_path/*|@loader_path/*|"")
                ;;
            *)
                echo "$dep"
                ;;
        esac
    done
}

resolve_dep() {
    dep=$1
    parent_dir=$2
    case "$dep" in
        @rpath/*)
            base=${dep#@rpath/}
            for dir in "$parent_dir" /opt/homebrew/opt/ffmpeg/lib /opt/homebrew/lib /usr/local/opt/ffmpeg/lib /usr/local/lib; do
                if [ -f "$dir/$base" ]; then
                    echo "$dir/$base"
                    return 0
                fi
            done
            return 1
            ;;
        /*)
            if [ -f "$dep" ]; then
                echo "$dep"
                return 0
            fi
            return 1
            ;;
        *)
            return 1
            ;;
    esac
}

list_deps "$MACOS_DIR/omawall" > "$QUEUE"

while [ -s "$QUEUE" ]; do
    NEXT="$WORK/next.txt"
    : > "$NEXT"
    while IFS= read -r dep; do
        [ -z "$dep" ] && continue
        resolved=$(resolve_dep "$dep" "$(dirname "$BIN_PATH")" || true)
        if [ -z "$resolved" ]; then
            echo "error: could not resolve non-system dependency: $dep" >&2
            exit 1
        fi
        real=$(cd "$(dirname "$resolved")" && pwd)/$(basename "$resolved")
        base=$(basename "$resolved")
        if ! grep -Fxq "$base" "$SEEN"; then
            echo "$base" >> "$SEEN"
            cp -L "$real" "$FW_DIR/$base"
            chmod 0755 "$FW_DIR/$base"
            list_deps "$FW_DIR/$base" >> "$NEXT" || true
        fi
    done < "$QUEUE"
    mv "$NEXT" "$QUEUE"
done

# Rewrite install names in the binary and every bundled framework dylib.
rewrite_macho() {
    target=$1
    otool -L "$target" | tail -n +2 | awk '{print $1}' | while IFS= read -r dep; do
        case "$dep" in
            /System/*|/usr/lib/*|@executable_path/*|"")
                ;;
            *)
                base=$(basename "$dep")
                if [ -f "$FW_DIR/$base" ]; then
                    install_name_tool -change "$dep" "@executable_path/../Frameworks/$base" "$target"
                fi
                ;;
        esac
    done
}

rewrite_macho "$MACOS_DIR/omawall"
for fw in "$FW_DIR"/*.dylib; do
    [ -e "$fw" ] || continue
    base=$(basename "$fw")
    install_name_tool -id "@executable_path/../Frameworks/$base" "$fw"
    rewrite_macho "$fw"
    codesign --force --sign - "$fw"
done

# Verify zero remaining /opt/homebrew or /usr/local references.
for bin in "$MACOS_DIR/omawall" "$FW_DIR"/*.dylib; do
    [ -e "$bin" ] || continue
    if otool -L "$bin" | tail -n +2 | grep -Eq '/opt/homebrew|/usr/local'; then
        echo "error: non-relocated path remains in $bin:" >&2
        otool -L "$bin" >&2
        exit 1
    fi
done

cat > "$MACOS_DIR/omawall-launcher" <<'EOF'
#!/bin/sh
exec "$(dirname "$0")/omawall" gui "$@"
EOF
chmod 0755 "$MACOS_DIR/omawall-launcher"

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleExecutable</key>
    <string>omawall-launcher</string>
    <key>CFBundleIdentifier</key>
    <string>com.omawall.app</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Omawall</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
EOF

codesign --force --deep --sign - "$APP"

ln -s /Applications "$WORK/dmg-root/Applications"
mkdir -p "$(dirname "$OUT_DMG")"
hdiutil create -volname "Omawall" -srcfolder "$WORK/dmg-root" -ov -format UDZO "$OUT_DMG"
