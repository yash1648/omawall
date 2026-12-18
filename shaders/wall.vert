#version 300 es
uniform vec2 scale;
out vec2 uv;
void main() {
    uv = vec2(gl_VertexID & 1, gl_VertexID >> 1);
    gl_Position = vec4((uv * 2.0 - 1.0) * vec2(scale.x, -scale.y), 0.0, 1.0);
}
