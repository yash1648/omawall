# Procedural wallpapers

Build with `cargo build --release --features procedural`. Pass `gradient`,
`particles`, `waves`, `noise`, or an absolute path to a `.owshader` file as
the procedural source. The effects use a rotating color ramp, two layers of
drifting lights, moving wave contours, or scrolling smooth noise.

For example, save this line as `tide.owshader` and supply its full path:

```text
waves 091A28 FFA76C 0.6 1.25
```

The five required fields, separated by ASCII whitespace, are:

1. Effect name, exactly as listed above.
2. Low color, six hexadecimal RGB digits without `#`.
3. High color, same format.
4. Speed multiplier from 0 (still) through 4.
5. Pattern scale from 0.25 through 4. Higher values fit more detail on screen.

Presets use `061526 61DBC0 1 1`. Files must be regular UTF-8 files up to
1024 bytes, not symlinks. Extra fields and comments are rejected. Omawall
reads the file at initialization and sends only validated numbers to a fixed
GLES3 program. Files cannot supply executable shader code, loops or includes.
