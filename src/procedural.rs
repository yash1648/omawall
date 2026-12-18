//! The owning output keeps its GLES3 context current for construction, draw and drop.
use anyhow::{Context, Result, anyhow, bail, ensure};
use glow::{self as gl, HasContext};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::{borrow::Cow, fs::File, io::Read, path::Path};

const LIMIT: usize = 1024;
const EFFECTS: [&str; 4] = ["gradient", "particles", "waves", "noise"];

struct Style {
    effect: i32,
    low: [f32; 3],
    high: [f32; 3],
    speed: f32,
    scale: f32,
}

fn rgb(value: &str) -> Result<[f32; 3]> {
    ensure!(
        value.len() == 6 && value.bytes().all(|b| b.is_ascii_hexdigit()),
        "expected RRGGBB color"
    );
    let n = u32::from_str_radix(value, 16)?;
    Ok([16, 8, 0].map(|shift| ((n >> shift) & 255u32) as f32 / 255.))
}

impl Style {
    fn load(spec: &str) -> Result<Self> {
        if EFFECTS.contains(&spec) {
            return Self::parse(&format!("{spec} 061526 61dbc0 1 1"));
        }
        let path = Path::new(spec);
        ensure!(
            path.is_absolute() && path.extension().is_some_and(|ext| ext == "owshader"),
            "expected a preset or absolute .owshader path"
        );
        #[cfg(unix)]
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
            .open(path)
            .with_context(|| format!("opening {spec}"))?;
        #[cfg(not(unix))]
        let file = File::open(path).with_context(|| format!("opening {spec}"))?;
        ensure!(file.metadata()?.is_file(), "expected regular shader file");
        let mut text = String::new();
        file.take(LIMIT as u64 + 1).read_to_string(&mut text)?;
        Self::parse(&text).with_context(|| format!("invalid shader: {spec}"))
    }

    fn parse(text: &str) -> Result<Self> {
        ensure!(text.len() <= LIMIT, "shader exceeds {LIMIT} bytes");
        let fields: Vec<_> = text.split_ascii_whitespace().collect();
        let &[name, low, high, speed, scale] = fields.as_slice() else {
            bail!("expected: effect RRGGBB RRGGBB speed scale");
        };
        let effect = EFFECTS
            .iter()
            .position(|&e| e == name)
            .context("unknown effect")?;
        let speed = speed.parse()?;
        let scale = scale.parse()?;
        ensure!((0.0..=4.0).contains(&speed), "speed outside 0..=4");
        ensure!((0.25..=4.0).contains(&scale), "scale outside 0.25..=4");
        Ok(Self {
            effect: effect as i32,
            low: rgb(low)?,
            high: rgb(high)?,
            speed,
            scale,
        })
    }
}

fn shader_source(raw: &str) -> Cow<'_, str> {
    if crate::platform::IS_GLES {
        Cow::Borrowed(raw)
    } else {
        Cow::Owned(
            raw.replacen("#version 300 es", "#version 330 core", 1)
                .replace("precision highp float;\n", ""),
        )
    }
}

pub struct Procedural {
    gl: gl::Context,
    program: gl::Program,
    vao: Option<gl::VertexArray>,
    frame: gl::UniformLocation,
}

impl Procedural {
    pub fn new(spec: &str) -> Result<Self> {
        let style = Style::load(spec)?;
        // SAFETY: the output supplies a current GL/GLES context and valid loader.
        unsafe {
            let gl = gl::Context::from_loader_function(crate::egl::proc_address);
            let program = gl.create_program().map_err(|e| anyhow!(e))?;
            let vao = if crate::platform::IS_GLES {
                None
            } else {
                Some(gl.create_vertex_array().map_err(|e| anyhow!(e))?)
            };
            let result = (|| {
                for (kind, source) in [(gl::VERTEX_SHADER, VERTEX), (gl::FRAGMENT_SHADER, FRAGMENT)]
                {
                    let shader = gl.create_shader(kind).map_err(|e| anyhow!(e))?;
                    let src = shader_source(source);
                    gl.shader_source(shader, &src);
                    gl.compile_shader(shader);
                    gl.attach_shader(program, shader);
                    // Attached shaders stay alive until program deletion, including on error.
                    gl.delete_shader(shader);
                    ensure!(
                        gl.get_shader_compile_status(shader),
                        "shader: {}",
                        gl.get_shader_info_log(shader)
                    );
                }
                gl.link_program(program);
                ensure!(
                    gl.get_program_link_status(program),
                    "link: {}",
                    gl.get_program_info_log(program)
                );
                let location = |name| {
                    gl.get_uniform_location(program, name)
                        .with_context(|| format!("missing uniform {name}"))
                };
                let frame = location("frame")?;
                gl.use_program(Some(program));
                gl.uniform_1_i32(Some(&location("effect")?), style.effect);
                gl.uniform_3_f32_slice(Some(&location("lowColor")?), &style.low);
                gl.uniform_3_f32_slice(Some(&location("highColor")?), &style.high);
                gl.uniform_2_f32(Some(&location("motion")?), style.speed, style.scale);
                Ok::<_, anyhow::Error>(frame)
            })();
            gl.use_program(None);
            if result.is_err() {
                if let Some(vao) = vao {
                    gl.delete_vertex_array(vao);
                }
                gl.delete_program(program);
            }
            Ok(Self {
                gl,
                program,
                vao,
                frame: result?,
            })
        }
    }

    pub fn draw(&self, w: u32, h: u32, seconds: f32) -> Result<()> {
        ensure!(
            w > 0 && h > 0 && seconds.is_finite(),
            "invalid procedural frame"
        );
        let (width, height) = (i32::try_from(w)?, i32::try_from(h)?);
        // SAFETY: same current context, linked program, no vertex buffers or client pointers.
        unsafe {
            let gl = &self.gl;
            gl.viewport(0, 0, width, height);
            gl.use_program(Some(self.program));
            if let Some(vao) = self.vao {
                gl.bind_vertex_array(Some(vao));
            }
            gl.uniform_3_f32(Some(&self.frame), w as f32, h as f32, seconds);
            gl.draw_arrays(gl::TRIANGLES, 0, 3);
            if self.vao.is_some() {
                gl.bind_vertex_array(None);
            }
            gl.use_program(None);
            let error = gl.get_error();
            ensure!(error == gl::NO_ERROR, "procedural GLES error {error:#x}");
        }
        Ok(())
    }
}

impl Drop for Procedural {
    fn drop(&mut self) {
        // SAFETY: output drops the renderer before releasing its current context.
        unsafe {
            if let Some(vao) = self.vao {
                self.gl.bind_vertex_array(None);
                self.gl.delete_vertex_array(vao);
            }
            self.gl.delete_program(self.program);
        }
    }
}

const VERTEX: &str = r#"#version 300 es
void main() {
    vec2 p = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);
    gl_Position = vec4(p, 0.0, 1.0);
}
"#;

const FRAGMENT: &str = r#"#version 300 es
precision highp float;
uniform vec3 frame, lowColor, highColor;
uniform vec2 motion;
uniform int effect;
out vec4 color;

float hash(vec2 p) {
    vec3 q = fract(p.xyx * vec3(.1031, .1030, .0973));
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

float field(vec2 p) {
    vec2 cell = floor(p);
    vec2 u = smoothstep(vec2(0), vec2(1), fract(p));
    return mix(mix(hash(cell), hash(cell + vec2(1,0)), u.x),
               mix(hash(cell + vec2(0,1)), hash(cell + vec2(1)), u.x), u.y);
}

float sparks(vec2 p, float t) {
    vec2 id = floor(p);
    float seed = hash(id);
    vec2 center = .22 + .56 * vec2(seed, hash(id + 15.7));
    vec2 delta = fract(p) - center;
    float r2 = dot(delta, delta);
    return (.6 + .4 * sin(t + seed * 31.0)) *
           (exp(-1200.0 * r2) + .18 * exp(-110.0 * r2));
}

void main() {
    vec2 p = (gl_FragCoord.xy - .5 * frame.xy) / frame.y * motion.y;
    float t = frame.z * motion.x;
    float v;
    if (effect == 0) {
        vec2 axis = vec2(cos(.2*t), sin(.2*t));
        v = smoothstep(-.8, .8, dot(p, axis) + .12 * sin(3.0*p.y + .4*t));
    } else if (effect == 1) {
        v = .045 + sparks(p * 9.0 - vec2(.11,.28)*t, t)
                 + .65 * sparks(p * 17.0 + vec2(.06,-.17)*t, .7*t);
    } else if (effect == 2) {
        float y = p.y + .11*sin(4.0*p.x + .6*t) + .05*sin(8.0*p.x - .4*t);
        float ridge = .5 + .5*cos(44.0*y + t);
        v = .08 + (.33 + .59*pow(ridge, 5.0)) * exp(-8.0*y*y);
    } else {
        vec2 q = 4.0*p + vec2(.13,-.09)*t;
        v = .6*field(q) + .28*field(2.1*q + .22*t) + .12*field(5.2*q);
    }
    color = vec4(mix(lowColor, highColor, clamp(v, 0.0, 1.0)), 1.0);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_and_custom_palette() -> Result<()> {
        for (i, name) in EFFECTS.iter().enumerate() {
            assert_eq!(Style::load(name)?.effect, i as i32);
        }
        let style = Style::parse("waves ff0000 00FFFF 0 0.25\n")?;
        assert_eq!(style.low, [1., 0., 0.]);
        assert_eq!(style.high, [0., 1., 1.]);
        assert_eq!((style.speed, style.scale), (0., 0.25));
        Ok(())
    }

    #[test]
    fn rejects_code_and_out_of_bounds_data() {
        for data in [
            "while(true) 000000 ffffff 1 1",
            "noise 000000 ffffff 1 1 #include",
            "waves +12345 ffffff 1 1",
            "gradient 000000 ffffff NaN 1",
            "particles 000000 ffffff 1 inf",
            "waves 000000 ffffff 4.1 1",
            "noise 000000 ffffff 1 0",
        ] {
            assert!(Style::parse(data).is_err(), "{data}");
        }
        assert!(Style::parse(&format!("noise 000000 ffffff 1 1{}", " ".repeat(LIMIT))).is_err());
        assert!(Style::load("relative.owshader").is_err());
        assert!(Style::load("/tmp/source.glsl").is_err());
    }
}
