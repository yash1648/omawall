#version 300 es
precision highp float;
uniform highp sampler2D plane0, plane1, plane2;
uniform int layoutId;
uniform mat3 conversion;
uniform vec3 offset;
uniform int tonemapId;
uniform float tonemapScale;
in vec2 uv;
out vec4 color;

// Inverse ST 2084 (PQ) EOTF. Input is the PQ-encoded signal in [0,1];
// output is linear light normalized so 1.0 == 10000 cd/m².
float pqInv(float x) {
    const float m1 = 0.1593017578;
    const float m2 = 78.84375;
    const float c1 = 0.8359375;
    const float c2 = 18.8515625;
    const float c3 = 18.6875;
    float xp = pow(clamp(x, 0.0, 1.0), 1.0 / m2);
    float num = max(xp - c1, 0.0);
    return pow(num / (c2 - c3 * xp), 1.0 / m1);
}

// Inverse HLG OETF (ARIB STD-B67). Output is scene-linear light in [0,1]
// (signal 1.0 maps to ~1000 cd/m² on an HLG reference display).
float hlgInv(float x) {
    const float a = 0.17883277;
    const float b = 0.28466892;
    const float c = 0.55991073;
    x = clamp(x, 0.0, 1.0);
    return x <= 0.5 ? (x * x) / 3.0 : (exp((x - c) / a) + b) / 12.0;
}

vec3 srgbEncode(vec3 x) {
    vec3 lo = x * 12.92;
    vec3 hi = 1.055 * pow(x, vec3(1.0 / 2.4)) - 0.055;
    return mix(lo, hi, step(vec3(0.0031308), x));
}

void main() {
    vec4 y = texture(plane0, uv);
    if (layoutId == 0) {
        color = vec4(y.rgb * y.a, 1.0);
        return;
    }
    vec4 c = texture(plane1, uv);
    vec3 samples;
    if (layoutId == 1) {
        samples = vec3(y.r, c.r, texture(plane2, uv).r);
    } else if (layoutId == 2) {
        samples = vec3(y.r, c.rg);
    } else {
        // ES 3.0 lacks normalized R16. Interpolate the bytes separately:
        // reconstruction is linear, so this also filters across byte carries.
        const vec2 weights = vec2(1.0, 256.0);
        vec2 v = layoutId == 3 ? texture(plane2, uv).rg : c.ba;
        samples = vec3(dot(y.rg, weights), dot(c.rg, weights), dot(v, weights));
    }
    vec3 rgb = conversion * (samples - offset);
    if (tonemapId != 0) {
        // HDR signal (PQ or HLG, BT.2020 RGB after conversion) -> linear,
        // scale so 1.0 is the SDR reference white (203 cd/m²), convert
        // BT.2020 -> BT.709 primaries, soft-clip highlights with a
        // per-channel Reinhard rolloff, then encode to sRGB. Applied only
        // when the output cannot accept HDR passthrough.
        vec3 lin = tonemapId == 1
            ? vec3(pqInv(rgb.x), pqInv(rgb.y), pqInv(rgb.z))
            : vec3(hlgInv(rgb.x), hlgInv(rgb.y), hlgInv(rgb.z));
        lin = max(lin, vec3(0.0)) * tonemapScale;
        // Column-major BT.2020 -> BT.709 matrix (both D65).
        const mat3 to709 = mat3(
            vec3(1.66049111, -0.12455053, -0.01802060),
            vec3(-0.58764111, 1.13289887, -0.15714356),
            vec3(-0.07285000, -0.00834838, 1.17516416));
        lin = max(to709 * lin, vec3(0.0));
        lin = lin / (1.0 + lin);
        rgb = srgbEncode(lin);
    }
    color = vec4(rgb, 1.0);
}
