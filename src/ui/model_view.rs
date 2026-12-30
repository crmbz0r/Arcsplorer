//! The 3D view of `.model` files, drawn with OpenGL inside the preview pane.

use std::sync::{Arc as Shared, Mutex};

use eframe::egui::{self, PointerButton, Rect, RichText, Sense, Ui, Vec2, vec2};
use eframe::egui_glow::{self, ShaderVersion};
use eframe::glow::{self, HasContext};

use super::theme::{self, SMALL};
use arcsplorer::model::Model;

const FOV: f32 = 0.6;

pub struct ModelView {
    yaw: f32,
    pitch: f32,
    /// 1 = everything fits.
    zoom: f32,
    pan: Vec2,
    textured: bool,
    wireframe: bool,
    pub hex: bool,
    gpu: Shared<Mutex<Option<Gpu>>>,
}

impl Default for ModelView {
    fn default() -> Self {
        Self {
            yaw: 0.35,
            pitch: 0.12,
            zoom: 1.0,
            pan: Vec2::ZERO,
            textured: true,
            wireframe: false,
            hex: false,
            gpu: Default::default(),
        }
    }
}

impl ModelView {
    /// Another file: show all of it, from the angle used so far.
    pub fn recenter(&mut self) {
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
    }

    pub fn switches(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let tab = |ui: &mut Ui, on: bool, text: &str| {
                ui.selectable_label(on, RichText::new(text).size(SMALL)).clicked()
            };
            if tab(ui, !self.hex, "3D") {
                self.hex = false;
            }
            if tab(ui, self.hex, "Bytes") {
                self.hex = true;
            }
            if !self.hex {
                ui.separator();
                if tab(ui, self.textured, "Textures") {
                    self.textured = !self.textured;
                }
                if tab(ui, self.wireframe, "Wireframe") {
                    self.wireframe = !self.wireframe;
                }
                if tab(ui, false, "Reset view") {
                    let d = Self::default();
                    (self.yaw, self.pitch) = (d.yaw, d.pitch);
                    self.recenter();
                }
            }
        });
    }

    /// `id` changes with every newly loaded file.
    pub fn show(&mut self, ui: &mut Ui, area: Rect, model: &Shared<Model>, id: u64) {
        let resp = ui.interact(area, ui.scope_id().with("model"), Sense::click_and_drag());
        let d = resp.drag_delta();
        let shift = ui.input(|i| i.modifiers.shift);
        if resp.dragged_by(PointerButton::Primary) && !shift {
            self.yaw += d.x * 0.01;
            self.pitch = (self.pitch + d.y * 0.01).clamp(-1.55, 1.55);
        } else if resp.dragged() {
            self.pan += d / (area.height().max(1.0) * self.zoom);
        }
        if resp.hovered() {
            let wheel = ui.input(|i| i.smooth_scroll_delta().y);
            self.zoom = (self.zoom * (wheel * 0.004).exp()).clamp(0.2, 40.0);
        }
        if resp.double_clicked() {
            self.recenter();
        }
        let hovered = resp.hovered();
        resp.on_hover_cursor(egui::CursorIcon::Grab);

        let (gpu, model) = (self.gpu.clone(), model.clone());
        let look = Look {
            matrix: self.matrix(&model, area.width() / area.height().max(1.0)),
            turn: rotation(self.yaw, self.pitch),
            textured: self.textured,
            wireframe: self.wireframe,
        };
        let draw = egui_glow::CallbackFn::new(move |_, painter| {
            let Ok(mut slot) = gpu.lock() else { return };
            // SAFETY: egui makes its context current before it calls us, and all
            // objects used were made by that same context.
            unsafe {
                let gl = painter.gl();
                if slot.is_none() {
                    *slot = Gpu::new(gl);
                }
                if let Some(g) = slot.as_mut() {
                    if g.id != id {
                        g.load(gl, &model, id);
                    }
                    g.draw(gl, &model, &look);
                }
            }
        });
        ui.painter().add(egui::PaintCallback { rect: area, callback: Shared::new(draw) });
        if !hovered {
            return;
        }
        let hint = "Drag to turn, right-drag to move, wheel to zoom";
        let place = area.left_bottom() + vec2(8.0, -6.0);
        ui.painter().text(place, egui::Align2::LEFT_BOTTOM, hint, theme::font(12.0), theme::DIM);
    }

    /// From model space to the screen, column by column.
    fn matrix(&self, m: &Model, aspect: f32) -> [f32; 16] {
        let r = m.radius;
        let fit = r / (FOV / 2.0).sin() / aspect.min(1.0);
        let dist = fit / self.zoom;
        // Never closer than the near plane, however far one zooms in.
        let (near, far) = ((dist - r * 1.5).max(dist * 0.02), dist + r * 1.5);
        let f = 1.0 / (FOV / 2.0).tan();
        let t = rotation(self.yaw, self.pitch);
        let c = m.center;
        let span = 2.0 * fit / f;
        let shift = [self.pan.x * span, -self.pan.y * span, -dist];
        // View: turn around the centre, then move away from the camera.
        let mut view = [0.0; 16];
        for col in 0..3 {
            for row in 0..3 {
                view[col * 4 + row] = t[col * 3 + row];
            }
        }
        for row in 0..3 {
            view[12 + row] = shift[row] - (0..3).map(|k| t[k * 3 + row] * c[k]).sum::<f32>();
        }
        view[15] = 1.0;
        let mut out = [0.0; 16];
        for col in 0..4 {
            let v = &view[col * 4..col * 4 + 4];
            out[col * 4] = f / aspect * v[0];
            out[col * 4 + 1] = f * v[1];
            out[col * 4 + 2] = -(far + near) / (far - near) * v[2] - 2.0 * far * near / (far - near) * v[3];
            out[col * 4 + 3] = -v[2];
        }
        out
    }
}

/// 3x3, column by column. The game's x axis points the other way, so it is flipped.
fn rotation(yaw: f32, pitch: f32) -> [f32; 9] {
    let ((sy, cy), (sp, cp)) = (yaw.sin_cos(), pitch.sin_cos());
    [-cy, -sy * sp, sy * cp, 0.0, cp, sp, sy, -cy * sp, cy * cp]
}

struct Look {
    matrix: [f32; 16],
    turn: [f32; 9],
    textured: bool,
    wireframe: bool,
}

struct Gpu {
    program: glow::Program,
    vao: glow::VertexArray,
    vertices: glow::Buffer,
    indices: glow::Buffer,
    textures: Vec<Option<glow::Texture>>,
    id: u64,
    desktop: bool,
}

const VERTEX: &str = "
uniform mat4 matrix;
uniform mat3 turn;
in vec3 pos;
in vec3 normal;
in vec2 uv;
out vec3 n;
out vec2 t;
void main() {
    gl_Position = matrix * vec4(pos, 1.0);
    n = turn * normal;
    t = vec2(uv.x, 1.0 - uv.y);
}";

const FRAGMENT: &str = "
uniform sampler2D image;
uniform vec4 color;
uniform float textured;
uniform float cut;
uniform float solid;
in vec3 n;
in vec2 t;
out vec4 result;
void main() {
    vec4 c = mix(vec4(0.74, 0.77, 0.80, 1.0), texture(image, t), textured) * color;
    if (c.a < cut) discard;
    vec3 m = normalize(n + vec3(0.0, 0.0, 0.00001));
    if (m.z < 0.0) m = -m;
    float light = 0.5 + 0.5 * dot(m, normalize(vec3(-0.45, 0.6, 0.75)));
    result = vec4(c.rgb * mix(0.42, 1.06, light), max(c.a, solid));
}";

impl Gpu {
    unsafe fn new(gl: &glow::Context) -> Option<Self> {
        let version = ShaderVersion::get(gl);
        let head = match version {
            ShaderVersion::Gl140 => "#version 140\n",
            ShaderVersion::Es300 => "#version 300 es\nprecision highp float;\n",
            // Older than anything Windows 10 runs on; the pane then stays empty.
            _ => return None,
        };
        // SAFETY: plain object creation in the current context.
        unsafe {
            let program = gl.create_program().ok()?;
            for (kind, text) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
                let s = gl.create_shader(kind).ok()?;
                gl.shader_source(s, &format!("{head}{text}"));
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    eprintln!("3D view: {}", gl.get_shader_info_log(s));
                    return None;
                }
                gl.attach_shader(program, s);
                gl.delete_shader(s);
            }
            for (i, name) in ["pos", "normal", "uv"].iter().enumerate() {
                gl.bind_attrib_location(program, i as u32, name);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                eprintln!("3D view: {}", gl.get_program_info_log(program));
                return None;
            }
            Some(Self {
                program,
                vao: gl.create_vertex_array().ok()?,
                vertices: gl.create_buffer().ok()?,
                indices: gl.create_buffer().ok()?,
                textures: vec![],
                id: u64::MAX,
                desktop: version == ShaderVersion::Gl140,
            })
        }
    }

    unsafe fn load(&mut self, gl: &glow::Context, m: &Model, id: u64) {
        self.id = id;
        let v: Vec<u8> = m
            .vertices
            .iter()
            .flat_map(|v| v.pos.into_iter().chain(v.normal).chain(v.uv))
            .flat_map(f32::to_le_bytes)
            .collect();
        let i: Vec<u8> = m.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        // SAFETY: the buffers hold exactly what the attribute layout describes, and
        // the reader made sure that every index is inside the vertex list.
        unsafe {
            for t in self.textures.drain(..).flatten() {
                gl.delete_texture(t);
            }
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vertices));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &v, glow::STATIC_DRAW);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.indices));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, &i, glow::STATIC_DRAW);
            for (at, (n, offset)) in [(3, 0), (3, 12), (2, 24)].into_iter().enumerate() {
                gl.enable_vertex_attrib_array(at as u32);
                gl.vertex_attrib_pointer_f32(at as u32, n, glow::FLOAT, false, 32, offset);
            }
            gl.bind_vertex_array(None);
            for t in &m.textures {
                let t = t.as_ref().and_then(|p| {
                    let t = gl.create_texture().ok()?;
                    gl.bind_texture(glow::TEXTURE_2D, Some(t));
                    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA as i32,
                        p.shown[0] as i32,
                        p.shown[1] as i32,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(&p.rgba)),
                    );
                    gl.generate_mipmap(glow::TEXTURE_2D);
                    for (k, v) in [
                        (glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR),
                        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                        (glow::TEXTURE_WRAP_S, glow::REPEAT),
                        (glow::TEXTURE_WRAP_T, glow::REPEAT),
                    ] {
                        gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
                    }
                    Some(t)
                });
                self.textures.push(t);
            }
        }
    }

    unsafe fn draw(&self, gl: &glow::Context, m: &Model, look: &Look) {
        // SAFETY: draws only what `load` uploaded; egui sets its own state again after us.
        unsafe {
            gl.enable(glow::DEPTH_TEST);
            gl.depth_mask(true);
            gl.depth_func(glow::LEQUAL);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT); // the scissor keeps this inside the pane
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::BLEND);
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
            if self.desktop && look.wireframe {
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
            }
            gl.use_program(Some(self.program));
            let place = |n: &str| gl.get_uniform_location(self.program, n);
            gl.uniform_matrix_4_f32_slice(place("matrix").as_ref(), false, &look.matrix);
            gl.uniform_matrix_3_f32_slice(place("turn").as_ref(), false, &look.turn);
            gl.uniform_1_i32(place("image").as_ref(), 0);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_vertex_array(Some(self.vao));
            let see_through = |shader: &str| shader.to_ascii_lowercase().contains("trans");
            // Solid parts first, so that see-through ones blend with them.
            for pass in [false, true] {
                for (i, part) in m.materials.iter().enumerate() {
                    if see_through(&part.shader) != pass || part.count == 0 {
                        continue;
                    }
                    let image = self.textures.get(i).copied().flatten().filter(|_| look.textured);
                    let cutout = part.shader.to_ascii_lowercase().contains("cutout");
                    let color = if image.is_some() { part.color } else { [1.0; 4] };
                    gl.bind_texture(glow::TEXTURE_2D, image);
                    gl.uniform_1_f32(place("textured").as_ref(), image.is_some() as u8 as f32);
                    gl.uniform_4_f32_slice(place("color").as_ref(), &color);
                    let cut = if cutout { 0.5 } else if pass { 0.04 } else { -1.0 };
                    gl.uniform_1_f32(place("cut").as_ref(), cut);
                    gl.uniform_1_f32(place("solid").as_ref(), if pass { 0.0 } else { 1.0 });
                    let start = part.start as i32 * 4;
                    let draw = || gl.draw_elements(glow::TRIANGLES, part.count as i32, glow::UNSIGNED_INT, start);
                    if pass {
                        // First only the distance of the nearest layer. Otherwise the
                        // order of the triangles decides what shines through.
                        gl.uniform_1_f32(place("cut").as_ref(), 0.5);
                        gl.color_mask(false, false, false, false);
                        draw();
                        gl.color_mask(true, true, true, true);
                        gl.uniform_1_f32(place("cut").as_ref(), cut);
                    }
                    draw();
                }
            }
            gl.bind_vertex_array(None);
            if self.desktop {
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            }
            gl.disable(glow::DEPTH_TEST);
        }
    }
}
