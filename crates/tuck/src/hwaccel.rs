// SPDX-License-Identifier: GPL-3.0-or-later
//! Preferences › General › Converting › Hardware Acceleration, for the
//! previews: the 3D previews drawn with the graphics card (GTK's own GL
//! context, offscreen: the same picture `model3d::Prepared::render` draws,
//! lit face by face the same way, with 4× multisampled edges), and the
//! video previews' hardware decoders in or out of GStreamer's choice.
//! Thumbnails stay on the processor: they are drawn on worker threads.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::sync::{Arc, Mutex, OnceLock};

use glow::HasContext;
use gstreamer as gst;
use gstreamer::prelude::*;
use gtk::gdk;
use gtk::prelude::*;
use tuck_core::model3d::{Prepared, Texture, View};

pub fn enabled() -> bool {
    crate::theme_ui::settings().hardware_acceleration
}

/// Apply the setting: the video decoders now, the 3D previews from the next
/// one opened.
pub fn apply(on: bool) {
    video_decoders(on);
}

// ---------------------------------------------------------------- videos

/// NVIDIA's driver (620.85) crashed the app in GTK 4.24's Vulkan renderer
/// as a software-decoded video (YUV frames: an XviD .avi's) was drawn at
/// under half its size, as the information panel draws it: GTK copies
/// such a frame into a new image to make its mipmaps, and the driver
/// crashed making that image (gsk_gpu_copy_image → gsk_vulkan_image_new →
/// libnvidia-glcore, 2026-12-22). With NVIDIA's driver loaded, GTK is told
/// to make no mipmaps (GSK_GPU_DISABLE=mipmap): a picture shown at under
/// half its size is filtered without them, which only shows on fine
/// detail. Called first thing in main, before GTK starts and any thread.
///
/// It crashed again in the same renderer for other videos: GTK uploads a
/// software-decoded frame through a mapped staging image, and the driver
/// crashed mapping its memory (gsk_vulkan_image_new_for_upload →
/// gsk_vulkan_direct_allocator_alloc → vkMapMemory → libnvidia-glcore,
/// 2026-12-23). So with NVIDIA's driver GTK draws with OpenGL
/// (GSK_RENDERER=gl), as it did before 4.16, unless GSK_RENDERER says
/// otherwise; the mipmaps stay off for whoever asks for Vulkan anyway.
pub fn nvidia_renderer() {
    if !std::path::Path::new("/sys/module/nvidia").exists() {
        return;
    }
    if std::env::var_os("GSK_RENDERER").is_none_or(|v| v.is_empty()) {
        // SAFETY: called first thing in main, with no other thread running.
        unsafe { std::env::set_var("GSK_RENDERER", "gl") };
    }
    let v = match std::env::var("GSK_GPU_DISABLE") {
        Ok(v) if v.split([',', ':', ' ']).any(|k| k == "mipmap" || k == "all") => return,
        Ok(v) if !v.is_empty() => format!("{v},mipmap"),
        _ => "mipmap".to_string(),
    };
    // SAFETY: called first thing in main, with no other thread running.
    unsafe { std::env::set_var("GSK_GPU_DISABLE", v) };
}

/// GStreamer's hardware video decoders (VA-API's va*dec, NVIDIA's nv*dec…,
/// whose kind says "Hardware") in GStreamer's choice at their own rank, or
/// out of it (rank none), for the video previews played from now on.
fn video_decoders(on: bool) {
    if gst::init().is_err() {
        return;
    }
    static RANKS: OnceLock<Mutex<HashMap<String, gst::Rank>>> = OnceLock::new();
    let Ok(mut ranks) = RANKS.get_or_init(Default::default).lock() else { return };
    for f in gst::Registry::get().features(gst::ElementFactory::static_type()) {
        let Ok(f) = f.downcast::<gst::ElementFactory>() else { continue };
        let kind = f.metadata(gst::ELEMENT_METADATA_KLASS).unwrap_or_default();
        if !(kind.contains("Decoder") && kind.contains("Hardware")) {
            continue;
        }
        let own = *ranks.entry(f.name().to_string()).or_insert_with(|| f.rank());
        f.set_rank(if on { own } else { gst::Rank::NONE });
    }
}

// ---------------------------------------------------------------- 3D

/// A 3D preview's frame drawn on the graphics card: `px`×`px` RGBA
/// (premultiplied, rows from the top), or None where it can't (no GL, a
/// driver that refuses): then the processor draws it.
pub fn render(model: &Arc<Prepared>, view: View, px: u32) -> Option<Vec<u8>> {
    if !enabled() {
        return None;
    }
    GPU.with(|g| {
        let mut g = g.borrow_mut();
        if g.is_none() {
            *g = Some(Gpu::new());
        }
        let slot = g.as_mut()?;
        let out = slot.as_mut()?.draw(model, view, px);
        if out.is_none() {
            // (once failed, the processor from then on)
            *slot = None;
        }
        out
    })
}

thread_local! {
    /// None: not tried yet; Some(None): no graphics card to draw with
    static GPU: RefCell<Option<Option<Gpu>>> = const { RefCell::new(None) };
}

struct Batch {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    tex: Option<glow::Texture>,
    count: i32,
}

struct Gpu {
    ctx: gdk::GLContext,
    gl: glow::Context,
    prog: glow::Program,
    u_rot: Option<glow::UniformLocation>,
    u_scale: Option<glow::UniformLocation>,
    u_textured: Option<glow::UniformLocation>,
    /// The multisampled frame and the one it is resolved into, for this size
    frame: Option<(u32, glow::Framebuffer, [glow::Renderbuffer; 2], glow::Framebuffer, glow::Renderbuffer)>,
    /// The models' triangles on the card, the latest last (Quick Look's
    /// and the information panel's: two at most)
    meshes: Vec<(std::sync::Weak<Prepared>, Vec<Batch>)>,
}

/// GL's functions: EGL's (Wayland, and GTK's X11 too since 4.14), else GLX's.
fn proc_address(name: &CStr) -> *const c_void {
    type GetProc = unsafe extern "C" fn(*const c_char) -> *const c_void;
    static LIBS: OnceLock<Vec<(libloading::Library, GetProc)>> = OnceLock::new();
    let libs = LIBS.get_or_init(|| {
        let mut v = Vec::new();
        for (lib, sym) in [("libEGL.so.1", &b"eglGetProcAddress\0"[..]), ("libGL.so.1", &b"glXGetProcAddressARB\0"[..])] {
            // SAFETY: loading the system's own GL libraries, whose function is
            // the documented `void *(*)(const char *)`
            unsafe {
                if let Ok(l) = libloading::Library::new(lib)
                    && let Ok(f) = l.get::<GetProc>(sym)
                {
                    let f = *f;
                    v.push((l, f));
                }
            }
        }
        v
    });
    for (_, f) in libs {
        // SAFETY: a NUL-terminated name; the loader returns null when unknown
        let p = unsafe { f(name.as_ptr()) };
        if !p.is_null() {
            return p;
        }
    }
    std::ptr::null()
}

const VERTEX: &str = "
in vec3 a_pos;
in vec2 a_uv;
in vec3 a_col;
uniform vec4 u_rot;   // sin, cos of the turn; sin, cos of the tilt
uniform vec2 u_scale;
out vec3 v_view;
out vec2 v_uv;
out vec3 v_col;
void main() {
    float x = a_pos.x * u_rot.y + a_pos.z * u_rot.x;
    float z = -a_pos.x * u_rot.x + a_pos.z * u_rot.y;
    float y2 = a_pos.y * u_rot.w - z * u_rot.z;
    float z2 = a_pos.y * u_rot.z + z * u_rot.w;
    v_view = vec3(x, y2, z2);
    v_uv = a_uv;
    v_col = a_col;
    gl_Position = vec4(x * u_scale.x, y2 * u_scale.y, -z2 * 0.5, 1.0);
}";

// (model3d's light: both sides lit, a little more facing the viewer)
const FRAGMENT: &str = "
uniform sampler2D u_tex;
uniform int u_textured;
in vec3 v_view;
in vec2 v_uv;
in vec3 v_col;
out vec4 o_color;
void main() {
    vec3 n = normalize(cross(dFdx(v_view), dFdy(v_view)));
    vec3 l = normalize(vec3(-0.35, 0.55, 0.75));
    float lum = min(0.28 + 0.62 * abs(dot(n, l)) + 0.10 * abs(n.z), 1.0);
    vec3 c = v_col;
    if (u_textured == 1) {
        c *= texture(u_tex, v_uv).rgb;
    }
    o_color = vec4(clamp(c * lum, 0.0, 1.0), 1.0);
}";

impl Gpu {
    fn new() -> Option<Gpu> {
        let ctx = gdk::Display::default()?.create_gl_context().ok()?;
        ctx.realize().ok()?;
        ctx.make_current();
        // SAFETY: the context is current; the loader gives its functions
        let gl = unsafe { glow::Context::from_loader_function_cstr(proc_address) };
        let es = ctx.api().contains(gdk::GLAPI::GLES);
        let head = if es { "#version 300 es\nprecision highp float;\n" } else { "#version 330 core\n" };
        // SAFETY: plain GL calls on the current context
        let prog = unsafe {
            let prog = gl.create_program().ok()?;
            for (kind, src) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
                let s = gl.create_shader(kind).ok()?;
                gl.shader_source(s, &format!("{head}{src}"));
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    eprintln!("3D preview: {}", gl.get_shader_info_log(s));
                    return None;
                }
                gl.attach_shader(prog, s);
            }
            gl.bind_attrib_location(prog, 0, "a_pos");
            gl.bind_attrib_location(prog, 1, "a_uv");
            gl.bind_attrib_location(prog, 2, "a_col");
            gl.link_program(prog);
            if !gl.get_program_link_status(prog) {
                eprintln!("3D preview: {}", gl.get_program_info_log(prog));
                return None;
            }
            prog
        };
        // SAFETY: as above
        let (u_rot, u_scale, u_textured) = unsafe {
            (gl.get_uniform_location(prog, "u_rot"), gl.get_uniform_location(prog, "u_scale"), gl.get_uniform_location(prog, "u_textured"))
        };
        gdk::GLContext::clear_current();
        if std::env::var_os("TUCK_ACTIONS").is_some() {
            eprintln!("3D preview: on the graphics card ({})", if es { "OpenGL ES" } else { "OpenGL" });
        }
        Some(Gpu { ctx, gl, prog, u_rot, u_scale, u_textured, frame: None, meshes: Vec::new() })
    }

    fn draw(&mut self, model: &Arc<Prepared>, view: View, px: u32) -> Option<Vec<u8>> {
        self.ctx.make_current();
        let out = self.draw_current(model, view, px);
        gdk::GLContext::clear_current();
        out
    }

    fn draw_current(&mut self, model: &Arc<Prepared>, view: View, px: u32) -> Option<Vec<u8>> {
        // (a Weak keeps the model's place taken: another can't be mistaken for it)
        let weak = Arc::downgrade(model);
        match self.meshes.iter().position(|(w, _)| w.ptr_eq(&weak)) {
            Some(i) => {
                let m = self.meshes.remove(i);
                self.meshes.push(m);
            }
            None => {
                if self.meshes.len() >= 2 {
                    let (_, old) = self.meshes.remove(0);
                    self.drop_batches(old);
                }
                let batches = model.gpu_batches().into_iter().filter_map(|(t, v)| self.upload(t.as_deref(), &v)).collect();
                self.meshes.push((weak, batches));
            }
        }
        let gl = &self.gl;
        let size = px.max(1) as i32;
        // SAFETY: plain GL calls on the current context, on objects made here
        unsafe {
            if self.frame.as_ref().map(|f| f.0) != Some(px) {
                if let Some((_, f, rb, rf, rr)) = self.frame.take() {
                    gl.delete_framebuffer(f);
                    gl.delete_framebuffer(rf);
                    for r in rb.into_iter().chain([rr]) {
                        gl.delete_renderbuffer(r);
                    }
                }
                let samples = gl.get_parameter_i32(glow::MAX_SAMPLES).clamp(1, 4);
                let f = gl.create_framebuffer().ok()?;
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
                let color = gl.create_renderbuffer().ok()?;
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
                gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, glow::RGBA8, size, size);
                gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(color));
                let depth = gl.create_renderbuffer().ok()?;
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
                gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, glow::DEPTH_COMPONENT24, size, size);
                gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::DEPTH_ATTACHMENT, glow::RENDERBUFFER, Some(depth));
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    return None;
                }
                let rf = gl.create_framebuffer().ok()?;
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(rf));
                let rr = gl.create_renderbuffer().ok()?;
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(rr));
                gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, size, size);
                gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(rr));
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    return None;
                }
                self.frame = Some((px, f, [color, depth], rf, rr));
            }
            let (_, f, _, rf, _) = self.frame.as_ref()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(*f));
            gl.viewport(0, 0, size, size);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.use_program(Some(self.prog));
            let (sy, cy) = view.yaw.sin_cos();
            let (sp, cp) = view.pitch.sin_cos();
            gl.uniform_4_f32(self.u_rot.as_ref(), sy, cy, sp, cp);
            // (model3d: the unit sphere 0.46 of the shorter side from the middle)
            gl.uniform_2_f32(self.u_scale.as_ref(), 0.92, 0.92);
            for b in self.meshes.last().map(|m| m.1.as_slice()).unwrap_or_default() {
                gl.uniform_1_i32(self.u_textured.as_ref(), i32::from(b.tex.is_some()));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, b.tex);
                gl.bind_vertex_array(Some(b.vao));
                gl.draw_arrays(glow::TRIANGLES, 0, b.count);
            }
            gl.bind_vertex_array(None);
            // (the samples averaged into the plain frame, read back)
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(*f));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(*rf));
            gl.blit_framebuffer(0, 0, size, size, 0, 0, size, size, glow::COLOR_BUFFER_BIT, glow::NEAREST);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(*rf));
            let mut rgba = vec![0u8; (size * size * 4) as usize];
            gl.read_pixels(0, 0, size, size, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut rgba)));
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            if gl.get_error() != glow::NO_ERROR {
                return None;
            }
            // (GL's rows from the bottom)
            let row = size as usize * 4;
            let mut out = vec![0u8; rgba.len()];
            for (y, line) in rgba.chunks_exact(row).enumerate() {
                let to = (size as usize - 1 - y) * row;
                out[to..to + row].copy_from_slice(line);
            }
            Some(out)
        }
    }

    fn upload(&self, tex: Option<&Texture>, verts: &[f32]) -> Option<Batch> {
        let gl = &self.gl;
        // SAFETY: plain GL calls on the current context
        unsafe {
            let vao = gl.create_vertex_array().ok()?;
            gl.bind_vertex_array(Some(vao));
            let vbo = gl.create_buffer().ok()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let bytes: Vec<u8> = verts.iter().flat_map(|f| f.to_ne_bytes()).collect();
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
            let stride = 8 * 4;
            for (i, (n, off)) in [(3, 0), (2, 3), (3, 5)].into_iter().enumerate() {
                gl.enable_vertex_attrib_array(i as u32);
                gl.vertex_attrib_pointer_f32(i as u32, n, glow::FLOAT, false, stride, off * 4);
            }
            gl.bind_vertex_array(None);
            let t = match tex {
                Some(t) if t.width > 0 && t.height > 0 && t.rgba.len() >= (t.width * t.height * 4) as usize => {
                    let id = gl.create_texture().ok()?;
                    gl.bind_texture(glow::TEXTURE_2D, Some(id));
                    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                    // (rows from the top: v 0 is the first row, as model3d samples)
                    gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, t.width as i32, t.height as i32, 0, glow::RGBA, glow::UNSIGNED_BYTE,
                                    glow::PixelUnpackData::Slice(Some(&t.rgba)));
                    gl.generate_mipmap(glow::TEXTURE_2D);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::REPEAT as i32);
                    Some(id)
                }
                _ => None,
            };
            Some(Batch { vao, vbo, tex: t, count: (verts.len() / 8) as i32 })
        }
    }

    fn drop_batches(&self, batches: Vec<Batch>) {
        // SAFETY: deleting what upload made, on the current context
        unsafe {
            for b in batches {
                self.gl.delete_vertex_array(b.vao);
                self.gl.delete_buffer(b.vbo);
                if let Some(t) = b.tex {
                    self.gl.delete_texture(t);
                }
            }
        }
    }
}
