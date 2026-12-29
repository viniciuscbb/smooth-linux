//! Optional hardware-accelerated OpenGL ES 2.0 / EGL compositor backend for Linux X11 ARGB32 overlays.
//!
//! Zero C `-dev` headers and zero external crate bindings: loads `libX11.so.6`, `libEGL.so.1`, and
//! `libGLESv2.so.2` cleanly at runtime via `libc::dlopen`, selects an `EGLConfig` whose
//! `EGL_NATIVE_VISUAL_ID` matches the window's 32-bit TrueColor ARGB visual, and renders the entire
//! retained `scene::Visual` tree directly on the GPU with analytical SDF glass, SDF soft drop shadows,
//! hardware bilinear layer/thumbnail quads, nested rounded clips, and cached VRAM textures.
//!
//! If EGL / OpenGL ES 2.0 or a matching 32-bit ARGB visual is unavailable (e.g. headless CI or
//! unsupported driver), `GpuSurface::new` returns `Err` and the shell falls back transparently to
//! the SWAR CPU compositor.
use crate::painter::Bitmap;
use crate::scene::{node_transform, node_val, ClipMode, NodeContent, Prop, Visual};
use smooth_shapes::color::Color;
use smooth_shapes::Rect;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;
use std::rc::Rc;
use std::time::Instant;
use tiny_skia::Transform;

type EGLDisplay = *mut c_void;
type EGLConfig = *mut c_void;
type EGLContext = *mut c_void;
type EGLSurface = *mut c_void;
type EGLNativeDisplayType = *mut c_void;
type EGLNativeWindowType = usize;
type EGLint = i32;
type EGLenum = u32;
type EGLBoolean = u32;

type GLenum = u32;
type GLuint = u32;
type GLint = i32;
type GLsizei = i32;
type GLfloat = f32;
type GLboolean = u8;
type GLbitfield = u32;

const EGL_FALSE: EGLBoolean = 0;
const EGL_NONE: EGLint = 0x3038;
const EGL_ALPHA_SIZE: EGLint = 0x3021;
const EGL_BLUE_SIZE: EGLint = 0x3022;
const EGL_GREEN_SIZE: EGLint = 0x3023;
const EGL_RED_SIZE: EGLint = 0x3024;
const EGL_NATIVE_VISUAL_ID: EGLint = 0x302E;
const EGL_SURFACE_TYPE: EGLint = 0x3033;
const EGL_WINDOW_BIT: EGLint = 0x0004;
const EGL_RENDERABLE_TYPE: EGLint = 0x3040;
const EGL_OPENGL_ES2_BIT: EGLint = 0x0004;
const EGL_OPENGL_ES_API: EGLenum = 0x30A0;
const EGL_CONTEXT_CLIENT_VERSION: EGLint = 0x3098;

const GL_COLOR_BUFFER_BIT: GLbitfield = 0x0000_4000;
const GL_BLEND: GLenum = 0x0BE2;
const GL_SCISSOR_TEST: GLenum = 0x0C11;
const GL_ONE: GLenum = 1;
const GL_ONE_MINUS_SRC_ALPHA: GLenum = 0x0303;
const GL_TRIANGLE_STRIP: GLenum = 0x0005;
const GL_FLOAT: GLenum = 0x1406;
const GL_UNSIGNED_BYTE: GLenum = 0x1401;
const GL_RGBA: GLenum = 0x1908;
const GL_TEXTURE_2D: GLenum = 0x0DE1;
const GL_TEXTURE0: GLenum = 0x84C0;
const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
const GL_LINEAR: GLint = 0x2601;
const GL_CLAMP_TO_EDGE: GLint = 0x812F;
const GL_UNPACK_ALIGNMENT: GLenum = 0x0CF5;
const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
const GL_VERTEX_SHADER: GLenum = 0x8B31;
const GL_COMPILE_STATUS: GLenum = 0x8B81;
const GL_LINK_STATUS: GLenum = 0x8B82;
const GL_RENDERER: GLenum = 0x1F01;

struct Libs {
    _x11: *mut c_void,
    _egl: *mut c_void,
    _gles: *mut c_void,

    x_open_display: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    x_close_display: unsafe extern "C" fn(*mut c_void) -> c_int,

    egl_get_display: unsafe extern "C" fn(EGLNativeDisplayType) -> EGLDisplay,
    egl_initialize: unsafe extern "C" fn(EGLDisplay, *mut EGLint, *mut EGLint) -> EGLBoolean,
    egl_bind_api: unsafe extern "C" fn(EGLenum) -> EGLBoolean,
    egl_choose_config: unsafe extern "C" fn(EGLDisplay, *const EGLint, *mut EGLConfig, EGLint, *mut EGLint) -> EGLBoolean,
    egl_get_config_attrib: unsafe extern "C" fn(EGLDisplay, EGLConfig, EGLint, *mut EGLint) -> EGLBoolean,
    egl_create_context: unsafe extern "C" fn(EGLDisplay, EGLConfig, EGLContext, *const EGLint) -> EGLContext,
    egl_create_window_surface: unsafe extern "C" fn(EGLDisplay, EGLConfig, EGLNativeWindowType, *const EGLint) -> EGLSurface,
    egl_make_current: unsafe extern "C" fn(EGLDisplay, EGLSurface, EGLSurface, EGLContext) -> EGLBoolean,
    egl_swap_buffers: unsafe extern "C" fn(EGLDisplay, EGLSurface) -> EGLBoolean,
    egl_swap_interval: unsafe extern "C" fn(EGLDisplay, EGLint) -> EGLBoolean,
    egl_destroy_surface: unsafe extern "C" fn(EGLDisplay, EGLSurface) -> EGLBoolean,
    egl_destroy_context: unsafe extern "C" fn(EGLDisplay, EGLContext) -> EGLBoolean,
    egl_terminate: unsafe extern "C" fn(EGLDisplay) -> EGLBoolean,

    gl_viewport: unsafe extern "C" fn(GLint, GLint, GLsizei, GLsizei),
    gl_enable: unsafe extern "C" fn(GLenum),
    gl_disable: unsafe extern "C" fn(GLenum),
    gl_blend_func: unsafe extern "C" fn(GLenum, GLenum),
    gl_clear_color: unsafe extern "C" fn(GLfloat, GLfloat, GLfloat, GLfloat),
    gl_clear: unsafe extern "C" fn(GLbitfield),
    gl_create_shader: unsafe extern "C" fn(GLenum) -> GLuint,
    gl_shader_source: unsafe extern "C" fn(GLuint, GLsizei, *const *const c_char, *const GLint),
    gl_compile_shader: unsafe extern "C" fn(GLuint),
    gl_get_shaderiv: unsafe extern "C" fn(GLuint, GLenum, *mut GLint),
    gl_get_shader_info_log: unsafe extern "C" fn(GLuint, GLsizei, *mut GLsizei, *mut c_char),
    gl_delete_shader: unsafe extern "C" fn(GLuint),
    gl_create_program: unsafe extern "C" fn() -> GLuint,
    gl_attach_shader: unsafe extern "C" fn(GLuint, GLuint),
    gl_link_program: unsafe extern "C" fn(GLuint),
    gl_get_programiv: unsafe extern "C" fn(GLuint, GLenum, *mut GLint),
    gl_delete_program: unsafe extern "C" fn(GLuint),
    gl_use_program: unsafe extern "C" fn(GLuint),
    gl_get_uniform_location: unsafe extern "C" fn(GLuint, *const c_char) -> GLint,
    gl_get_attrib_location: unsafe extern "C" fn(GLuint, *const c_char) -> GLint,
    gl_uniform1i: unsafe extern "C" fn(GLint, GLint),
    gl_uniform1f: unsafe extern "C" fn(GLint, GLfloat),
    gl_uniform2f: unsafe extern "C" fn(GLint, GLfloat, GLfloat),
    gl_uniform4f: unsafe extern "C" fn(GLint, GLfloat, GLfloat, GLfloat, GLfloat),
    gl_uniform_matrix3fv: unsafe extern "C" fn(GLint, GLsizei, GLboolean, *const GLfloat),
    gl_enable_vertex_attrib_array: unsafe extern "C" fn(GLuint),
    gl_vertex_attrib_pointer: unsafe extern "C" fn(GLuint, GLint, GLenum, GLboolean, GLsizei, *const c_void),
    gl_draw_arrays: unsafe extern "C" fn(GLenum, GLint, GLsizei),
    gl_gen_textures: unsafe extern "C" fn(GLsizei, *mut GLuint),
    gl_delete_textures: unsafe extern "C" fn(GLsizei, *const GLuint),
    gl_bind_texture: unsafe extern "C" fn(GLenum, GLuint),
    gl_active_texture: unsafe extern "C" fn(GLenum),
    gl_tex_parameteri: unsafe extern "C" fn(GLenum, GLenum, GLint),
    gl_tex_image_2d: unsafe extern "C" fn(GLenum, GLint, GLint, GLsizei, GLsizei, GLint, GLenum, GLenum, *const c_void),
    gl_tex_sub_image_2d: unsafe extern "C" fn(GLenum, GLint, GLint, GLint, GLsizei, GLsizei, GLenum, GLenum, *const c_void),
    gl_pixel_storei: unsafe extern "C" fn(GLenum, GLint),
    gl_get_string: unsafe extern "C" fn(GLenum) -> *const u8,
}

unsafe fn open_lib(names: &[&str]) -> Result<*mut c_void, String> {
    for name in names {
        let Ok(c) = CString::new(*name) else { continue };
        let h = libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if !h.is_null() {
            return Ok(h);
        }
    }
    Err(format!("could not load {}", names.first().copied().unwrap_or("library")))
}

unsafe fn sym<T: Copy>(lib: *mut c_void, name: &str) -> Result<T, String> {
    let c = CString::new(name).map_err(|_| name.to_string())?;
    let p = libc::dlsym(lib, c.as_ptr());
    if p.is_null() {
        return Err(format!("missing symbol {name}"));
    }
    Ok(std::mem::transmute_copy(&p))
}

impl Libs {
    fn load() -> Result<Self, String> {
        unsafe {
            let x11 = open_lib(&["libX11.so.6", "libX11.so"])?;
            let egl = open_lib(&["libEGL.so.1", "libEGL.so"])?;
            let gles = open_lib(&["libGLESv2.so.2", "libGLESv2.so"])?;
            Ok(Self {
                _x11: x11,
                _egl: egl,
                _gles: gles,
                x_open_display: sym(x11, "XOpenDisplay")?,
                x_close_display: sym(x11, "XCloseDisplay")?,
                egl_get_display: sym(egl, "eglGetDisplay")?,
                egl_initialize: sym(egl, "eglInitialize")?,
                egl_bind_api: sym(egl, "eglBindAPI")?,
                egl_choose_config: sym(egl, "eglChooseConfig")?,
                egl_get_config_attrib: sym(egl, "eglGetConfigAttrib")?,
                egl_create_context: sym(egl, "eglCreateContext")?,
                egl_create_window_surface: sym(egl, "eglCreateWindowSurface")?,
                egl_make_current: sym(egl, "eglMakeCurrent")?,
                egl_swap_buffers: sym(egl, "eglSwapBuffers")?,
                egl_swap_interval: sym(egl, "eglSwapInterval")?,
                egl_destroy_surface: sym(egl, "eglDestroySurface")?,
                egl_destroy_context: sym(egl, "eglDestroyContext")?,
                egl_terminate: sym(egl, "eglTerminate")?,
                gl_viewport: sym(gles, "glViewport")?,
                gl_enable: sym(gles, "glEnable")?,
                gl_disable: sym(gles, "glDisable")?,
                gl_blend_func: sym(gles, "glBlendFunc")?,
                gl_clear_color: sym(gles, "glClearColor")?,
                gl_clear: sym(gles, "glClear")?,
                gl_create_shader: sym(gles, "glCreateShader")?,
                gl_shader_source: sym(gles, "glShaderSource")?,
                gl_compile_shader: sym(gles, "glCompileShader")?,
                gl_get_shaderiv: sym(gles, "glGetShaderiv")?,
                gl_get_shader_info_log: sym(gles, "glGetShaderInfoLog")?,
                gl_delete_shader: sym(gles, "glDeleteShader")?,
                gl_create_program: sym(gles, "glCreateProgram")?,
                gl_attach_shader: sym(gles, "glAttachShader")?,
                gl_link_program: sym(gles, "glLinkProgram")?,
                gl_get_programiv: sym(gles, "glGetProgramiv")?,
                gl_delete_program: sym(gles, "glDeleteProgram")?,
                gl_use_program: sym(gles, "glUseProgram")?,
                gl_get_uniform_location: sym(gles, "glGetUniformLocation")?,
                gl_get_attrib_location: sym(gles, "glGetAttribLocation")?,
                gl_uniform1i: sym(gles, "glUniform1i")?,
                gl_uniform1f: sym(gles, "glUniform1f")?,
                gl_uniform2f: sym(gles, "glUniform2f")?,
                gl_uniform4f: sym(gles, "glUniform4f")?,
                gl_uniform_matrix3fv: sym(gles, "glUniformMatrix3fv")?,
                gl_enable_vertex_attrib_array: sym(gles, "glEnableVertexAttribArray")?,
                gl_vertex_attrib_pointer: sym(gles, "glVertexAttribPointer")?,
                gl_draw_arrays: sym(gles, "glDrawArrays")?,
                gl_gen_textures: sym(gles, "glGenTextures")?,
                gl_delete_textures: sym(gles, "glDeleteTextures")?,
                gl_bind_texture: sym(gles, "glBindTexture")?,
                gl_active_texture: sym(gles, "glActiveTexture")?,
                gl_tex_parameteri: sym(gles, "glTexParameteri")?,
                gl_tex_image_2d: sym(gles, "glTexImage2D")?,
                gl_tex_sub_image_2d: sym(gles, "glTexSubImage2D")?,
                gl_pixel_storei: sym(gles, "glPixelStorei")?,
                gl_get_string: sym(gles, "glGetString")?,
            })
        }
    }
}

const VERT_SRC: &str = r#"
precision highp float;
attribute vec2 a_pos;
uniform mat3 u_mat;
uniform vec2 u_size;
uniform vec2 u_screen;
varying vec2 v_uv;
varying vec2 v_local;
varying vec2 v_screen;
void main() {
    v_uv = a_pos;
    v_local = a_pos * u_size;
    vec3 sp = u_mat * vec3(v_local, 1.0);
    v_screen = sp.xy;
    vec2 ndc = vec2(sp.x / u_screen.x * 2.0 - 1.0, 1.0 - sp.y / u_screen.y * 2.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
}
"#;

const CLIP_HELPER: &str = r#"
float sdRoundBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}
float clipAlpha(vec2 sp, vec4 c0, float r0, vec4 c1, float r1, vec2 fade) {
    float a = 1.0;
    if (c0.z > 0.0 && c0.w > 0.0) {
        vec2 half0 = c0.zw * 0.5;
        float d0 = sdRoundBox(sp - (c0.xy + half0), half0, min(r0, min(half0.x, half0.y)));
        a *= clamp(0.5 - d0, 0.0, 1.0);
    }
    if (c1.z > 0.0 && c1.w > 0.0) {
        vec2 half1 = c1.zw * 0.5;
        float d1 = sdRoundBox(sp - (c1.xy + half1), half1, min(r1, min(half1.x, half1.y)));
        a *= clamp(0.5 - d1, 0.0, 1.0);
        if (fade.x > 0.5) {
            float t = clamp((sp.y - c1.y) / fade.x, 0.0, 1.0);
            a *= t * t * (3.0 - 2.0 * t);
        }
        if (fade.y > 0.5) {
            float b = clamp((c1.y + c1.w - sp.y) / fade.y, 0.0, 1.0);
            a *= b * b * (3.0 - 2.0 * b);
        }
    }
    return a;
}
"#;

fn frag_tex() -> String {
    format!(
        r#"
precision highp float;
varying vec2 v_uv;
varying vec2 v_local;
varying vec2 v_screen;
uniform sampler2D u_tex;
uniform float u_opacity;
uniform vec2 u_size;
uniform float u_rad;
uniform vec4 u_clip0;
uniform float u_rad0;
uniform vec4 u_clip1;
uniform float u_rad1;
uniform vec2 u_fade;
{CLIP_HELPER}
void main() {{
    vec4 col = texture2D(u_tex, v_uv);
    float a = u_opacity * clipAlpha(v_screen, u_clip0, u_rad0, u_clip1, u_rad1, u_fade);
    if (u_rad > 0.01) {{
        vec2 h = u_size * 0.5;
        float d = sdRoundBox(v_local - h, h, min(u_rad, min(h.x, h.y)));
        a *= clamp(0.5 - d, 0.0, 1.0);
    }}
    gl_FragColor = col * a;
}}
"#
    )
}

fn frag_shape() -> String {
    format!(
        r#"
precision highp float;
varying vec2 v_uv;
varying vec2 v_local;
varying vec2 v_screen;
uniform vec2 u_size;
uniform float u_rad;
uniform vec4 u_fill;
uniform vec4 u_stroke;
uniform float u_stroke_w;
uniform float u_opacity;
uniform int u_mode; // 0 = rounded rect + stroke, 1 = radial bloom
uniform vec4 u_clip0;
uniform float u_rad0;
uniform vec4 u_clip1;
uniform float u_rad1;
uniform vec2 u_fade;
{CLIP_HELPER}
void main() {{
    float ca = u_opacity * clipAlpha(v_screen, u_clip0, u_rad0, u_clip1, u_rad1, u_fade);
    if (ca <= 0.001) discard;
    if (u_mode == 1) {{
        vec2 c = u_size * 0.5;
        float r = max(min(c.x, c.y), 1.0);
        float d = length(v_local - c) / r;
        float g = (d < 0.55) ? mix(1.0, 0.35, d / 0.55) : mix(0.35, 0.0, clamp((d - 0.55) / 0.45, 0.0, 1.0));
        float a = u_fill.a * g * ca;
        gl_FragColor = vec4(u_fill.rgb * a, a);
        return;
    }}
    vec2 h = u_size * 0.5;
    float r = min(u_rad, min(h.x, h.y));
    float d = sdRoundBox(v_local - h, h, r);
    float outer = clamp(0.5 - d, 0.0, 1.0);
    vec4 out_c = vec4(0.0);
    if (u_fill.a > 0.001) {{
        float fa = u_fill.a * outer;
        out_c = vec4(u_fill.rgb * fa, fa);
    }}
    if (u_stroke.a > 0.001 && u_stroke_w > 0.01) {{
        float inner = clamp(0.5 - (d + u_stroke_w), 0.0, 1.0);
        float sa = u_stroke.a * clamp(outer - inner, 0.0, 1.0);
        vec4 sc = vec4(u_stroke.rgb * sa, sa);
        out_c = sc + out_c * (1.0 - sa);
    }}
    gl_FragColor = out_c * ca;
}}
"#
    )
}

fn frag_glass() -> String {
    format!(
        r#"
precision highp float;
varying vec2 v_uv;
varying vec2 v_local;
varying vec2 v_screen;
uniform sampler2D u_bg;
uniform int u_has_bg;
uniform vec2 u_screen;
uniform vec2 u_size;
uniform float u_rad;
uniform vec4 u_tint_top;
uniform vec4 u_tint_bot;
uniform vec4 u_rim;
uniform float u_sheen;
uniform float u_opacity;
uniform vec4 u_clip0;
uniform float u_rad0;
uniform vec4 u_clip1;
uniform float u_rad1;
uniform vec2 u_fade;
{CLIP_HELPER}
void main() {{
    vec2 h = u_size * 0.5;
    float r = min(u_rad, min(h.x, h.y));
    float d = sdRoundBox(v_local - h, h, r);
    float mask = clamp(0.5 - d, 0.0, 1.0);
    if (mask <= 0.001) discard;
    float ca = u_opacity * clipAlpha(v_screen, u_clip0, u_rad0, u_clip1, u_rad1, u_fade);
    float t = clamp(v_local.y / max(u_size.y, 1.0), 0.0, 1.0);

    vec4 tint = mix(u_tint_top, u_tint_bot, t);
    float sa = (u_sheen > 0.0 && t < 0.32) ? u_sheen * (1.0 - t / 0.32) : 0.0;
    vec4 over = vec4(sa + tint.rgb * tint.a * (1.0 - sa), sa + tint.a * (1.0 - sa));

    vec4 base = vec4(0.0);
    if (u_has_bg == 1) {{
        vec2 uv = clamp(v_screen / u_screen, vec2(0.001), vec2(0.999));
        // Subtle 5-tap GPU micro-polish on the pre-blurred backdrop for silky smooth gradients.
        vec2 px = vec2(1.5) / u_screen;
        vec4 b0 = texture2D(u_bg, uv);
        vec4 b1 = texture2D(u_bg, uv + vec2(px.x, 0.0));
        vec4 b2 = texture2D(u_bg, uv - vec2(px.x, 0.0));
        vec4 b3 = texture2D(u_bg, uv + vec2(0.0, px.y));
        vec4 b4 = texture2D(u_bg, uv - vec2(0.0, px.y));
        vec4 bg = (b0 * 2.0 + b1 + b2 + b3 + b4) / 6.0;
        base = over + vec4(bg.rgb, 1.0) * (1.0 - over.a);
        base.a = 1.0;
    }} else {{
        base = over;
    }}

    // 1px analytical crisp rim border with subtle top specular lift
    if (u_rim.a > 0.004) {{
        float inner = clamp(0.5 - (d + 1.0), 0.0, 1.0);
        float edge = clamp(mask - inner, 0.0, 1.0);
        float rim_boost = (t < 0.35) ? mix(1.45, 1.0, t / 0.35) : mix(1.0, 0.80, (t - 0.35) / 0.65);
        float ra = min(u_rim.a * rim_boost, 0.65) * edge;
        base = vec4(u_rim.rgb * ra, ra) + base * (1.0 - ra);
    }}

    gl_FragColor = base * (mask * ca);
}}
"#
    )
}

fn frag_shadow() -> String {
    format!(
        r#"
precision highp float;
varying vec2 v_local;
varying vec2 v_screen;
uniform vec2 u_box_origin;
uniform vec2 u_box_size;
uniform float u_rad;
uniform float u_reach;
uniform float u_alpha;
uniform float u_opacity;
uniform vec4 u_clip0;
uniform float u_rad0;
uniform vec4 u_clip1;
uniform float u_rad1;
uniform vec2 u_fade;
{CLIP_HELPER}
void main() {{
    vec2 h = u_box_size * 0.5;
    float r = min(u_rad, min(h.x, h.y));
    vec2 p = v_local - u_box_origin - h;
    // Punch out the glass interior cleanly so translucent glass never darkens from its own shadow.
    float d_body = sdRoundBox(p, h, r);
    float outside = clamp(d_body + 0.5, 0.0, 1.0);
    if (outside <= 0.001) discard;
    float dy = u_reach * 0.24;
    float d_sh = sdRoundBox(p - vec2(0.0, dy), h, r);
    float sigma = max(u_reach * 0.44, 1.5);
    float x = max(d_sh, 0.0) / sigma;
    float falloff = exp(-0.85 * x * x - 0.35 * x);
    float a = u_alpha * 0.62 * falloff * outside * u_opacity * clipAlpha(v_screen, u_clip0, u_rad0, u_clip1, u_rad1, u_fade);
    gl_FragColor = vec4(0.0, 0.0, 0.0, a);
}}
"#
    )
}

struct Prog {
    id: GLuint,
    a_pos: GLuint,
    u_mat: GLint,
    u_size: GLint,
    u_screen: GLint,
    u_opacity: GLint,
    u_clip0: GLint,
    u_rad0: GLint,
    u_clip1: GLint,
    u_rad1: GLint,
    u_fade: GLint,
}

struct CachedTex {
    tex: GLuint,
    ver: u64,
    w: u32,
    h: u32,
    last_frame: u64,
}

#[derive(Clone, Copy, Default)]
struct ClipSlot {
    rect: [f32; 4],
    rad: f32,
    fade: [f32; 2],
}

#[derive(Clone, Copy, Default)]
struct ClipStack {
    slots: [ClipSlot; 2],
    depth: usize,
}

impl ClipStack {
    fn push(&self, r: [f32; 4], rad: f32, fade: [f32; 2]) -> Self {
        let mut next = *self;
        if next.depth < 2 {
            next.slots[next.depth] = ClipSlot { rect: r, rad, fade };
            next.depth += 1;
        } else {
            // Intersect into slot 1 if deeper than 2
            let cur = next.slots[1].rect;
            let x0 = cur[0].max(r[0]);
            let y0 = cur[1].max(r[1]);
            let x1 = (cur[0] + cur[2]).min(r[0] + r[2]);
            let y1 = (cur[1] + cur[3]).min(r[1] + r[3]);
            next.slots[1].rect = [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)];
            next.slots[1].rad = next.slots[1].rad.max(rad);
            next.slots[1].fade = [next.slots[1].fade[0].max(fade[0]), next.slots[1].fade[1].max(fade[1])];
        }
        next
    }
}

pub struct GpuSurface {
    libs: Libs,
    x_dpy: *mut c_void,
    egl_dpy: EGLDisplay,
    egl_ctx: EGLContext,
    egl_surf: EGLSurface,
    width: u32,
    height: u32,
    renderer: String,

    p_tex: Prog,
    u_tex_sampler: GLint,
    u_tex_rad: GLint,

    p_shape: Prog,
    u_shape_rad: GLint,
    u_shape_fill: GLint,
    u_shape_stroke: GLint,
    u_shape_stroke_w: GLint,
    u_shape_mode: GLint,

    p_glass: Prog,
    u_glass_bg: GLint,
    u_glass_has_bg: GLint,
    u_glass_rad: GLint,
    u_glass_tint_top: GLint,
    u_glass_tint_bot: GLint,
    u_glass_rim: GLint,
    u_glass_sheen: GLint,

    p_shadow: Prog,
    u_sh_origin: GLint,
    u_sh_size: GLint,
    u_sh_rad: GLint,
    u_sh_reach: GLint,
    u_sh_alpha: GLint,

    textures: HashMap<u64, CachedTex>,
    frame_no: u64,
}

const QUAD: [f32; 8] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];

fn compile_shader(libs: &Libs, kind: GLenum, src: &str) -> Result<GLuint, String> {
    unsafe {
        let s = (libs.gl_create_shader)(kind);
        if s == 0 {
            return Err("glCreateShader failed".into());
        }
        let c = CString::new(src).map_err(|_| "shader NUL".to_string())?;
        let ptr = c.as_ptr();
        (libs.gl_shader_source)(s, 1, &ptr, ptr::null());
        (libs.gl_compile_shader)(s);
        let mut ok = 0;
        (libs.gl_get_shaderiv)(s, GL_COMPILE_STATUS, &mut ok);
        if ok == 0 {
            let mut buf = [0u8; 512];
            let mut len = 0;
            (libs.gl_get_shader_info_log)(s, buf.len() as GLsizei, &mut len, buf.as_mut_ptr() as *mut c_char);
            (libs.gl_delete_shader)(s);
            let msg = String::from_utf8_lossy(&buf[..len.max(0) as usize]).into_owned();
            return Err(format!("shader compile failed: {msg}"));
        }
        Ok(s)
    }
}

fn link_prog(libs: &Libs, frag_src: &str) -> Result<Prog, String> {
    unsafe {
        let vs = compile_shader(libs, GL_VERTEX_SHADER, VERT_SRC)?;
        let fs = match compile_shader(libs, GL_FRAGMENT_SHADER, frag_src) {
            Ok(s) => s,
            Err(e) => {
                (libs.gl_delete_shader)(vs);
                return Err(e);
            }
        };
        let id = (libs.gl_create_program)();
        (libs.gl_attach_shader)(id, vs);
        (libs.gl_attach_shader)(id, fs);
        (libs.gl_link_program)(id);
        (libs.gl_delete_shader)(vs);
        (libs.gl_delete_shader)(fs);
        let mut ok = 0;
        (libs.gl_get_programiv)(id, GL_LINK_STATUS, &mut ok);
        if ok == 0 {
            (libs.gl_delete_program)(id);
            return Err("program link failed".into());
        }
        let loc = |name: &str| {
            let c = CString::new(name).unwrap();
            (libs.gl_get_uniform_location)(id, c.as_ptr())
        };
        let a_pos = {
            let c = CString::new("a_pos").unwrap();
            (libs.gl_get_attrib_location)(id, c.as_ptr()).max(0) as GLuint
        };
        Ok(Prog {
            id,
            a_pos,
            u_mat: loc("u_mat"),
            u_size: loc("u_size"),
            u_screen: loc("u_screen"),
            u_opacity: loc("u_opacity"),
            u_clip0: loc("u_clip0"),
            u_rad0: loc("u_rad0"),
            u_clip1: loc("u_clip1"),
            u_rad1: loc("u_rad1"),
            u_fade: loc("u_fade"),
        })
    }
}

fn uloc(libs: &Libs, prog: GLuint, name: &str) -> GLint {
    let c = CString::new(name).unwrap();
    unsafe { (libs.gl_get_uniform_location)(prog, c.as_ptr()) }
}

/// Convert `tiny_skia::Transform` to column-major 3×3 matrix for OpenGL `glUniformMatrix3fv`.
fn tf_to_mat3(tf: Transform) -> [f32; 9] {
    [
        tf.sx, tf.ky, 0.0,
        tf.kx, tf.sy, 0.0,
        tf.tx, tf.ty, 1.0,
    ]
}

impl GpuSurface {
    /// Attempt to initialize an EGL + OpenGL ES 2.0 surface bound to X11 window `x11_window`
    /// matching `visual32`. Returns `Err` cleanly if hardware EGL / ARGB32 visual is unavailable.
    pub fn new(x11_window: u32, visual32: u32, width: u32, height: u32) -> Result<Self, String> {
        if x11_window == 0 || width == 0 || height == 0 || std::env::var_os("DISPLAY").is_none() {
            return Err("no X11 display".into());
        }
        let libs = Libs::load()?;
        unsafe {
            let x_dpy = (libs.x_open_display)(ptr::null());
            if x_dpy.is_null() {
                return Err("XOpenDisplay failed".into());
            }
            let egl_dpy = (libs.egl_get_display)(x_dpy);
            if egl_dpy.is_null() {
                (libs.x_close_display)(x_dpy);
                return Err("eglGetDisplay failed".into());
            }
            let (mut maj, mut min) = (0, 0);
            if (libs.egl_initialize)(egl_dpy, &mut maj, &mut min) == EGL_FALSE {
                (libs.x_close_display)(x_dpy);
                return Err("eglInitialize failed".into());
            }
            let _ = (libs.egl_bind_api)(EGL_OPENGL_ES_API);
            let attrs: [EGLint; 13] = [
                EGL_SURFACE_TYPE, EGL_WINDOW_BIT,
                EGL_RENDERABLE_TYPE, EGL_OPENGL_ES2_BIT,
                EGL_RED_SIZE, 8,
                EGL_GREEN_SIZE, 8,
                EGL_BLUE_SIZE, 8,
                EGL_ALPHA_SIZE, 8,
                EGL_NONE,
            ];
            let mut configs: [EGLConfig; 64] = [ptr::null_mut(); 64];
            let mut count: EGLint = 0;
            if (libs.egl_choose_config)(egl_dpy, attrs.as_ptr(), configs.as_mut_ptr(), configs.len() as EGLint, &mut count) == EGL_FALSE
                || count <= 0
            {
                (libs.egl_terminate)(egl_dpy);
                (libs.x_close_display)(x_dpy);
                return Err("no RGBA8 EGL config".into());
            }
            let mut chosen: EGLConfig = ptr::null_mut();
            for &cfg in &configs[..count as usize] {
                let mut vid: EGLint = 0;
                if (libs.egl_get_config_attrib)(egl_dpy, cfg, EGL_NATIVE_VISUAL_ID, &mut vid) != EGL_FALSE
                    && vid as u32 == visual32
                {
                    chosen = cfg;
                    break;
                }
            }
            if chosen.is_null() {
                (libs.egl_terminate)(egl_dpy);
                (libs.x_close_display)(x_dpy);
                return Err("no matching 32-bit ARGB EGL visual".into());
            }
            let ctx_attrs: [EGLint; 3] = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
            let egl_ctx = (libs.egl_create_context)(egl_dpy, chosen, ptr::null_mut(), ctx_attrs.as_ptr());
            if egl_ctx.is_null() {
                (libs.egl_terminate)(egl_dpy);
                (libs.x_close_display)(x_dpy);
                return Err("eglCreateContext failed".into());
            }
            let egl_surf = (libs.egl_create_window_surface)(egl_dpy, chosen, x11_window as EGLNativeWindowType, ptr::null());
            if egl_surf.is_null() {
                (libs.egl_destroy_context)(egl_dpy, egl_ctx);
                (libs.egl_terminate)(egl_dpy);
                (libs.x_close_display)(x_dpy);
                return Err("eglCreateWindowSurface failed".into());
            }
            if (libs.egl_make_current)(egl_dpy, egl_surf, egl_surf, egl_ctx) == EGL_FALSE {
                (libs.egl_destroy_surface)(egl_dpy, egl_surf);
                (libs.egl_destroy_context)(egl_dpy, egl_ctx);
                (libs.egl_terminate)(egl_dpy);
                (libs.x_close_display)(x_dpy);
                return Err("eglMakeCurrent failed".into());
            }
            let _ = (libs.egl_swap_interval)(egl_dpy, 0);

            let renderer = {
                let p = (libs.gl_get_string)(GL_RENDERER);
                if p.is_null() {
                    "OpenGL ES 2.0".into()
                } else {
                    CStr::from_ptr(p as *const c_char).to_string_lossy().trim().to_owned()
                }
            };

            let p_tex = match link_prog(&libs, &frag_tex()) {
                Ok(p) => p,
                Err(e) => {
                    cleanup_egl(&libs, x_dpy, egl_dpy, egl_ctx, egl_surf);
                    return Err(e);
                }
            };
            let p_shape = match link_prog(&libs, &frag_shape()) {
                Ok(p) => p,
                Err(e) => {
                    (libs.gl_delete_program)(p_tex.id);
                    cleanup_egl(&libs, x_dpy, egl_dpy, egl_ctx, egl_surf);
                    return Err(e);
                }
            };
            let p_glass = match link_prog(&libs, &frag_glass()) {
                Ok(p) => p,
                Err(e) => {
                    (libs.gl_delete_program)(p_tex.id);
                    (libs.gl_delete_program)(p_shape.id);
                    cleanup_egl(&libs, x_dpy, egl_dpy, egl_ctx, egl_surf);
                    return Err(e);
                }
            };
            let p_shadow = match link_prog(&libs, &frag_shadow()) {
                Ok(p) => p,
                Err(e) => {
                    (libs.gl_delete_program)(p_tex.id);
                    (libs.gl_delete_program)(p_shape.id);
                    (libs.gl_delete_program)(p_glass.id);
                    cleanup_egl(&libs, x_dpy, egl_dpy, egl_ctx, egl_surf);
                    return Err(e);
                }
            };

            let u_tex_sampler = uloc(&libs, p_tex.id, "u_tex");
            let u_tex_rad = uloc(&libs, p_tex.id, "u_rad");

            let u_shape_rad = uloc(&libs, p_shape.id, "u_rad");
            let u_shape_fill = uloc(&libs, p_shape.id, "u_fill");
            let u_shape_stroke = uloc(&libs, p_shape.id, "u_stroke");
            let u_shape_stroke_w = uloc(&libs, p_shape.id, "u_stroke_w");
            let u_shape_mode = uloc(&libs, p_shape.id, "u_mode");

            let u_glass_bg = uloc(&libs, p_glass.id, "u_bg");
            let u_glass_has_bg = uloc(&libs, p_glass.id, "u_has_bg");
            let u_glass_rad = uloc(&libs, p_glass.id, "u_rad");
            let u_glass_tint_top = uloc(&libs, p_glass.id, "u_tint_top");
            let u_glass_tint_bot = uloc(&libs, p_glass.id, "u_tint_bot");
            let u_glass_rim = uloc(&libs, p_glass.id, "u_rim");
            let u_glass_sheen = uloc(&libs, p_glass.id, "u_sheen");

            let u_sh_origin = uloc(&libs, p_shadow.id, "u_box_origin");
            let u_sh_size = uloc(&libs, p_shadow.id, "u_box_size");
            let u_sh_rad = uloc(&libs, p_shadow.id, "u_rad");
            let u_sh_reach = uloc(&libs, p_shadow.id, "u_reach");
            let u_sh_alpha = uloc(&libs, p_shadow.id, "u_alpha");

            Ok(Self {
                libs,
                x_dpy,
                egl_dpy,
                egl_ctx,
                egl_surf,
                width,
                height,
                renderer,
                p_tex,
                u_tex_sampler,
                u_tex_rad,
                p_shape,
                u_shape_rad,
                u_shape_fill,
                u_shape_stroke,
                u_shape_stroke_w,
                u_shape_mode,
                p_glass,
                u_glass_bg,
                u_glass_has_bg,
                u_glass_rad,
                u_glass_tint_top,
                u_glass_tint_bot,
                u_glass_rim,
                u_glass_sheen,
                p_shadow,
                u_sh_origin,
                u_sh_size,
                u_sh_rad,
                u_sh_reach,
                u_sh_alpha,
                textures: HashMap::new(),
                frame_no: 0,
            })
        }
    }

    /// Human-readable OpenGL ES renderer name (e.g. `"AMD Radeon ..."` or `"Mesa Intel(R) ..."`).
    pub fn renderer_name(&self) -> &str {
        &self.renderer
    }

    fn bind_current(&self) -> bool {
        unsafe { (self.libs.egl_make_current)(self.egl_dpy, self.egl_surf, self.egl_surf, self.egl_ctx) != EGL_FALSE }
    }

    /// Clear the full overlay to transparent `(0, 0, 0, 0)` and swap.
    pub fn clear(&mut self) -> bool {
        if !self.bind_current() {
            return false;
        }
        unsafe {
            (self.libs.gl_disable)(GL_SCISSOR_TEST);
            (self.libs.gl_viewport)(0, 0, self.width as GLsizei, self.height as GLsizei);
            (self.libs.gl_clear_color)(0.0, 0.0, 0.0, 0.0);
            (self.libs.gl_clear)(GL_COLOR_BUFFER_BIT);
            (self.libs.egl_swap_buffers)(self.egl_dpy, self.egl_surf) != EGL_FALSE
        }
    }

    /// Render the entire scene graph + live window thumbnails directly on the GPU and swap buffers.
    pub fn render(
        &mut self,
        root: &Visual,
        backdrop: Option<&Bitmap>,
        thumbs: &[(Rect, f32, Rc<Bitmap>)],
        now: Instant,
    ) -> bool {
        if !self.bind_current() {
            return false;
        }
        self.frame_no = self.frame_no.wrapping_add(1);
        unsafe {
            (self.libs.gl_disable)(GL_SCISSOR_TEST);
            (self.libs.gl_viewport)(0, 0, self.width as GLsizei, self.height as GLsizei);
            (self.libs.gl_enable)(GL_BLEND);
            (self.libs.gl_blend_func)(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
            (self.libs.gl_clear_color)(0.0, 0.0, 0.0, 0.0);
            (self.libs.gl_clear)(GL_COLOR_BUFFER_BIT);
        }

        let bg_tex = backdrop.and_then(|b| {
            let pm = b.pixmap()?;
            let key = 0xB000_0000_0000_0000u64 ^ b.id;
            Some(self.upload_rgba(key, b.id, pm.width(), pm.height(), pm.data()))
        });

        let root_size = (self.width as f32, self.height as f32);
        self.walk_node(root, bg_tex, now, Transform::identity(), root_size, 1.0, ClipStack::default());

        for (r, rad, bmp) in thumbs {
            if let Some(pm) = bmp.pixmap() {
                let key = 0xA000_0000_0000_0000u64 ^ bmp.id;
                let tex = self.upload_rgba(key, bmp.id, pm.width(), pm.height(), pm.data());
                let tf = Transform::from_translate(r.x, r.y);
                self.draw_tex(tex, tf, r.w, r.h, *rad, 1.0, ClipStack::default());
            }
        }

        // Evict stale VRAM textures not touched in the last 180 frames.
        let frame = self.frame_no;
        let libs_del = self.libs.gl_delete_textures;
        self.textures.retain(|_, t| {
            let keep = frame.wrapping_sub(t.last_frame) < 180;
            if !keep && t.tex != 0 {
                unsafe {
                    libs_del(1, &t.tex);
                }
            }
            keep
        });

        unsafe { (self.libs.egl_swap_buffers)(self.egl_dpy, self.egl_surf) != EGL_FALSE }
    }

    fn upload_rgba(&mut self, key: u64, ver: u64, w: u32, h: u32, rgba: &[u8]) -> GLuint {
        let frame = self.frame_no;
        if let Some(entry) = self.textures.get_mut(&key) {
            entry.last_frame = frame;
            if entry.ver == ver && entry.w == w && entry.h == h {
                return entry.tex;
            }
            let tex = entry.tex;
            unsafe {
                (self.libs.gl_bind_texture)(GL_TEXTURE_2D, tex);
                (self.libs.gl_pixel_storei)(GL_UNPACK_ALIGNMENT, 1);
                if entry.w == w && entry.h == h {
                    (self.libs.gl_tex_sub_image_2d)(GL_TEXTURE_2D, 0, 0, 0, w as GLsizei, h as GLsizei, GL_RGBA, GL_UNSIGNED_BYTE, rgba.as_ptr() as *const c_void);
                } else {
                    (self.libs.gl_tex_image_2d)(GL_TEXTURE_2D, 0, GL_RGBA as GLint, w as GLsizei, h as GLsizei, 0, GL_RGBA, GL_UNSIGNED_BYTE, rgba.as_ptr() as *const c_void);
                    entry.w = w;
                    entry.h = h;
                }
            }
            entry.ver = ver;
            return tex;
        }
        let mut tex: GLuint = 0;
        unsafe {
            (self.libs.gl_gen_textures)(1, &mut tex);
            (self.libs.gl_bind_texture)(GL_TEXTURE_2D, tex);
            (self.libs.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            (self.libs.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            (self.libs.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (self.libs.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (self.libs.gl_pixel_storei)(GL_UNPACK_ALIGNMENT, 1);
            (self.libs.gl_tex_image_2d)(GL_TEXTURE_2D, 0, GL_RGBA as GLint, w as GLsizei, h as GLsizei, 0, GL_RGBA, GL_UNSIGNED_BYTE, rgba.as_ptr() as *const c_void);
        }
        self.textures.insert(key, CachedTex { tex, ver, w, h, last_frame: frame });
        tex
    }

    fn set_common(&self, p: &Prog, tf: Transform, w: f32, h: f32, op: f32, clip: ClipStack) {
        let mat = tf_to_mat3(tf);
        unsafe {
            (self.libs.gl_use_program)(p.id);
            (self.libs.gl_uniform_matrix3fv)(p.u_mat, 1, 0, mat.as_ptr());
            (self.libs.gl_uniform2f)(p.u_size, w, h);
            (self.libs.gl_uniform2f)(p.u_screen, self.width as f32, self.height as f32);
            (self.libs.gl_uniform1f)(p.u_opacity, op);
            let s0 = clip.slots[0];
            let s1 = clip.slots[1];
            (self.libs.gl_uniform4f)(p.u_clip0, s0.rect[0], s0.rect[1], s0.rect[2], s0.rect[3]);
            (self.libs.gl_uniform1f)(p.u_rad0, s0.rad);
            (self.libs.gl_uniform4f)(p.u_clip1, s1.rect[0], s1.rect[1], s1.rect[2], s1.rect[3]);
            (self.libs.gl_uniform1f)(p.u_rad1, s1.rad);
            (self.libs.gl_uniform2f)(p.u_fade, s1.fade[0].max(s0.fade[0]), s1.fade[1].max(s0.fade[1]));
            (self.libs.gl_enable_vertex_attrib_array)(p.a_pos);
            (self.libs.gl_vertex_attrib_pointer)(p.a_pos, 2, GL_FLOAT, 0, 0, QUAD.as_ptr() as *const c_void);
        }
    }

    fn draw_tex(&self, tex: GLuint, tf: Transform, w: f32, h: f32, rad: f32, op: f32, clip: ClipStack) {
        if w <= 0.0 || h <= 0.0 || op <= 0.002 {
            return;
        }
        self.set_common(&self.p_tex, tf, w, h, op, clip);
        unsafe {
            (self.libs.gl_active_texture)(GL_TEXTURE0);
            (self.libs.gl_bind_texture)(GL_TEXTURE_2D, tex);
            (self.libs.gl_uniform1i)(self.u_tex_sampler, 0);
            (self.libs.gl_uniform1f)(self.u_tex_rad, rad);
            (self.libs.gl_draw_arrays)(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_shape(&self, tf: Transform, w: f32, h: f32, rad: f32, fill: Color, stroke: Color, stroke_w: f32, mode: i32, op: f32, clip: ClipStack) {
        if w <= 0.0 || h <= 0.0 || op <= 0.002 {
            return;
        }
        self.set_common(&self.p_shape, tf, w, h, op, clip);
        unsafe {
            (self.libs.gl_uniform1f)(self.u_shape_rad, rad);
            (self.libs.gl_uniform4f)(self.u_shape_fill, fill.r, fill.g, fill.b, fill.a);
            (self.libs.gl_uniform4f)(self.u_shape_stroke, stroke.r, stroke.g, stroke.b, stroke.a);
            (self.libs.gl_uniform1f)(self.u_shape_stroke_w, stroke_w);
            (self.libs.gl_uniform1i)(self.u_shape_mode, mode);
            (self.libs.gl_draw_arrays)(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_shadow(&self, tf: Transform, w: f32, h: f32, rad: f32, reach: f32, alpha: f32, op: f32, clip: ClipStack) {
        if w <= 1.0 || h <= 1.0 || alpha <= 0.01 || reach <= 1.0 || op <= 0.002 {
            return;
        }
        let pad = (reach * 1.15).ceil();
        let stf = tf.pre_translate(-pad, -pad);
        self.set_common(&self.p_shadow, stf, w + pad * 2.0, h + pad * 2.0, op, clip);
        unsafe {
            (self.libs.gl_uniform2f)(self.u_sh_origin, pad, pad);
            (self.libs.gl_uniform2f)(self.u_sh_size, w, h);
            (self.libs.gl_uniform1f)(self.u_sh_rad, rad);
            (self.libs.gl_uniform1f)(self.u_sh_reach, reach);
            (self.libs.gl_uniform1f)(self.u_sh_alpha, alpha);
            (self.libs.gl_draw_arrays)(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_glass(
        &self,
        tf: Transform,
        w: f32,
        h: f32,
        rad: f32,
        bg_tex: Option<GLuint>,
        solid: bool,
        tint_top: Color,
        tint_bot: Color,
        rim: Color,
        sheen: f32,
        op: f32,
        clip: ClipStack,
    ) {
        if w <= 1.0 || h <= 1.0 || op <= 0.002 {
            return;
        }
        self.set_common(&self.p_glass, tf, w, h, op, clip);
        unsafe {
            if let Some(tex) = bg_tex.filter(|_| !solid) {
                (self.libs.gl_active_texture)(GL_TEXTURE0);
                (self.libs.gl_bind_texture)(GL_TEXTURE_2D, tex);
                (self.libs.gl_uniform1i)(self.u_glass_bg, 0);
                (self.libs.gl_uniform1i)(self.u_glass_has_bg, 1);
            } else {
                (self.libs.gl_uniform1i)(self.u_glass_has_bg, 0);
            }
            (self.libs.gl_uniform1f)(self.u_glass_rad, rad);
            (self.libs.gl_uniform4f)(self.u_glass_tint_top, tint_top.r, tint_top.g, tint_top.b, tint_top.a);
            (self.libs.gl_uniform4f)(self.u_glass_tint_bot, tint_bot.r, tint_bot.g, tint_bot.b, tint_bot.a);
            (self.libs.gl_uniform4f)(self.u_glass_rim, rim.r, rim.g, rim.b, rim.a);
            (self.libs.gl_uniform1f)(self.u_glass_sheen, if solid { 0.0 } else { sheen });
            (self.libs.gl_draw_arrays)(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_node(
        &mut self,
        v: &Visual,
        bg_tex: Option<GLuint>,
        now: Instant,
        parent_tf: Transform,
        parent_size: (f32, f32),
        parent_op: f32,
        clip: ClipStack,
    ) {
        let n = v.0.borrow();
        if !n.visible {
            return;
        }
        let op = (node_val(&n, Prop::Opacity, n.opacity.value(now), now) * parent_op).clamp(0.0, 1.0);
        if op <= 0.002 {
            return;
        }
        let (tf, w, h, radius) = node_transform(&n, now, parent_tf, parent_size);

        match &n.content {
            NodeContent::Empty => {}
            NodeContent::Solid(col) => {
                self.draw_shape(tf, w, h, 0.0, *col, Color::BLACK.alpha(0.0), 0.0, 0, op, clip);
            }
            NodeContent::Radial(col) => {
                self.draw_shape(tf, w, h, 0.0, *col, Color::BLACK.alpha(0.0), 0.0, 1, op, clip);
            }
            NodeContent::Rounded { fill, stroke, stroke_w, radius: rr } => {
                let rad = if radius > 0.0 { radius } else { *rr };
                self.draw_shape(tf, w, h, rad, *fill, *stroke, *stroke_w, 0, op, clip);
            }
            NodeContent::Layer(pm_cell) => {
                if let Some(pm) = pm_cell.borrow().as_ref() {
                    let key = Rc::as_ptr(&v.0) as usize as u64;
                    let ver = n.layer_ver.get();
                    let tex = self.upload_rgba(key, ver, pm.width(), pm.height(), pm.data());
                    let dw = if w > 0.0 { w } else { pm.width() as f32 };
                    let dh = if h > 0.0 { h } else { pm.height() as f32 };
                    self.draw_tex(tex, tf, dw, dh, 0.0, op, clip);
                }
            }
            NodeContent::Bitmap(bmp) => {
                if let Some(pm) = bmp.pixmap() {
                    let key = 0xC000_0000_0000_0000u64 ^ bmp.id;
                    let tex = self.upload_rgba(key, bmp.id, pm.width(), pm.height(), pm.data());
                    let dw = if w > 0.0 { w } else { pm.width() as f32 };
                    let dh = if h > 0.0 { h } else { pm.height() as f32 };
                    self.draw_tex(tex, tf, dw, dh, 0.0, op, clip);
                }
            }
            NodeContent::Glass { shadow_alpha, shadow_reach, tint_top, tint_bot, rim, over_blur, solid, radius: rr, .. } => {
                let rad = if radius > 0.0 { radius } else { *rr };
                self.draw_shadow(tf, w, h, rad, *shadow_reach, *shadow_alpha, op, clip);
                let sheen = if *over_blur { 0.09 } else { 0.12 };
                self.draw_glass(tf, w, h, rad, bg_tex, *solid, *tint_top, *tint_bot, rim.0, sheen, op, clip);
            }
            NodeContent::Wave { color, levels, .. } => {
                if w > 0.0 && h > 0.0 {
                    let nbars = 5usize;
                    let gap = (w * 0.12).max(1.5);
                    let bw = ((w - gap * (nbars - 1) as f32) / nbars as f32).max(1.5);
                    for i in 0..nbars {
                        let lvl = levels[i].value(now).clamp(0.16, 1.0);
                        let bh = (h * lvl).max(bw);
                        let bx = i as f32 * (bw + gap);
                        let by = (h - bh) * 0.5;
                        let btf = tf.pre_translate(bx, by);
                        self.draw_shape(btf, bw, bh, bw * 0.5, *color, Color::BLACK.alpha(0.0), 0.0, 0, op, clip);
                    }
                }
            }
        }

        if n.children.is_empty() {
            return;
        }

        let child_clip = match n.clip {
            ClipMode::None => clip,
            ClipMode::Inset | ClipMode::Rounded(_) => {
                if w <= 0.5 || h <= 0.5 {
                    return;
                }
                let r = match n.clip {
                    ClipMode::Rounded(rr) => if rr > 0.0 { rr } else { radius },
                    _ => 0.0,
                };
                let scale_avg = (tf.sx.abs() + tf.sy.abs()) * 0.5;
                clip.push(
                    [tf.tx, tf.ty, w * tf.sx.abs(), h * tf.sy.abs()],
                    r * scale_avg,
                    [n.fade_top * tf.sy.abs(), n.fade_bottom * tf.sy.abs()],
                )
            }
        };

        let children: Vec<Visual> = n.children.clone();
        drop(n);
        for c in &children {
            self.walk_node(c, bg_tex, now, tf, (w, h), op, child_clip);
        }
    }
}

unsafe fn cleanup_egl(libs: &Libs, x_dpy: *mut c_void, egl_dpy: EGLDisplay, egl_ctx: EGLContext, egl_surf: EGLSurface) {
    let _ = (libs.egl_make_current)(egl_dpy, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
    if !egl_surf.is_null() {
        let _ = (libs.egl_destroy_surface)(egl_dpy, egl_surf);
    }
    if !egl_ctx.is_null() {
        let _ = (libs.egl_destroy_context)(egl_dpy, egl_ctx);
    }
    if !egl_dpy.is_null() {
        let _ = (libs.egl_terminate)(egl_dpy);
    }
    if !x_dpy.is_null() {
        let _ = (libs.x_close_display)(x_dpy);
    }
}

impl Drop for GpuSurface {
    fn drop(&mut self) {
        let _ = self.bind_current();
        unsafe {
            for t in self.textures.values() {
                if t.tex != 0 {
                    (self.libs.gl_delete_textures)(1, &t.tex);
                }
            }
            self.textures.clear();
            (self.libs.gl_delete_program)(self.p_tex.id);
            (self.libs.gl_delete_program)(self.p_shape.id);
            (self.libs.gl_delete_program)(self.p_glass.id);
            (self.libs.gl_delete_program)(self.p_shadow.id);
            cleanup_egl(&self.libs, self.x_dpy, self.egl_dpy, self.egl_ctx, self.egl_surf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_affine_transform_to_gl_mat3() {
        let tf = Transform::from_translate(12.0, 34.0).pre_scale(2.0, 3.0);
        let m = tf_to_mat3(tf);
        assert_eq!(m, [2.0, 0.0, 0.0, 0.0, 3.0, 0.0, 12.0, 34.0, 1.0]);
    }

    #[test]
    fn graceful_fallback_for_invalid_window() {
        assert!(GpuSurface::new(0, 0, 100, 100).is_err());
    }

    #[test]
    fn shaders_build_valid_glsl_strings() {
        assert!(frag_glass().contains("sdRoundBox"));
        assert!(frag_shadow().contains("d_body"));
        assert!(frag_tex().contains("clipAlpha"));
        assert!(frag_shape().contains("u_stroke_w"));
    }
}
