#version 300 es
precision highp float;
uniform highp sampler2D plane0, plane1, plane2;
uniform int layoutId;
uniform mat3 conversion;
uniform vec3 offset;
in vec2 uv;
out vec4 color;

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
    color = vec4(conversion * (samples - offset), 1.0);
}
