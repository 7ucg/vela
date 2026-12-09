//! Velora GPU backend (M4): paint `velora-engine::DrawCmd`s with wgpu.
//!
//! This renders the *same* draw commands the software rasterizer handles, as
//! instanced axis-aligned quads, and reads the pixels back. It is written to
//! match `velora_engine::rasterize` byte-for-byte: integer pixel bounds (the
//! same rounding as `fill_rect`), the background painted as a full-canvas quad,
//! a non-sRGB target and REPLACE blending so colors pass through unchanged. The
//! cross-check lives in `tests/matches_software.rs`.
//!
//! Only *surface creation* differs per platform; this offscreen path is the
//! portable core (see `spikes/wgpu-mobile` for the on-device surface variant).

use std::borrow::Cow;
use velora_engine::{text_pixels, Color, DrawCmd, Pixmap, Rect};

/// One instance uploaded to the GPU: a pixel-space quad rect + an rgba color,
/// plus an optional SDF shape so the fragment shader can carve rounded corners
/// and strokes out of the quad (a hard pixel-center in/out test, matching the
/// CPU rasterizer's `in_round_rect` exactly — no anti-aliasing — so readback
/// stays byte-identical).
#[repr(C)]
#[derive(Clone, Copy)]
struct Inst {
    rect: [f32; 4],  // quad draw bounds x0, y0, x1, y1 (clip-clamped)
    color: [f32; 4], // rgba 0..1
    // kind (0 = plain quad, 1 = rounded fill, 2 = border ring), radius, stroke
    // width, unused. kind 0 skips the SDF test entirely.
    shape: [f32; 4],
    srect: [f32; 4], // full (unclamped) shape rect x, y, w, h for the SDF test
}

impl Inst {
    /// A plain filled quad (no SDF carving).
    fn plain(rect: [f32; 4], color: [f32; 4]) -> Self {
        Inst {
            rect,
            color,
            shape: [0.0; 4],
            srect: [0.0; 4],
        }
    }
}

/// Integer pixel bounds for a rect, byte-identical to `velora_engine`'s
/// `pixel_bounds`: origin truncated, far edge rounded, clamped to the canvas
/// AND the active `clip`. A rect fully outside the clip collapses to zero area.
fn bounds(x: f32, y: f32, w: f32, h: f32, cw: u32, ch: u32, clip: Rect) -> [f32; 4] {
    let lo_x = x.max(0.0).max(clip.x);
    let lo_y = y.max(0.0).max(clip.y);
    let hi_x = (x + w).min(clip.x + clip.w);
    let hi_y = (y + h).min(clip.y + clip.h);
    let x0 = (lo_x as i64).clamp(0, cw as i64) as u32;
    let y0 = (lo_y as i64).clamp(0, ch as i64) as u32;
    let x1 = (hi_x.round() as i64).clamp(0, cw as i64) as u32;
    let y1 = (hi_y.round() as i64).clamp(0, ch as i64) as u32;
    [x0 as f32, y0 as f32, x1.max(x0) as f32, y1.max(y0) as f32]
}

/// Intersection of two rects (zero size if they don't overlap) — mirrors
/// `velora_engine`'s clip-stack intersection so clipping matches byte-for-byte.
fn intersect(a: Rect, b: Rect) -> Rect {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    Rect {
        x,
        y,
        w: (right - x).max(0.0),
        h: (bottom - y).max(0.0),
    }
}

fn col(c: Color) -> [f32; 4] {
    [
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
        c[3] as f32 / 255.0,
    ]
}

/// Build the instance list: the background as a full-canvas quad, then one quad
/// per draw command (text uses the same muted placeholder as the CPU path).
fn instances(cmds: &[DrawCmd], w: u32, h: u32, bg: Color) -> Vec<Inst> {
    let mut v = vec![Inst::plain([0.0, 0.0, w as f32, h as f32], col(bg))];
    // Clip stack mirroring the CPU rasterizer: solid quads only, so clamping
    // each quad's bounds to the active clip rect clips the fill byte-for-byte —
    // no scissor pass needed.
    let full = Rect {
        x: 0.0,
        y: 0.0,
        w: w as f32,
        h: h as f32,
    };
    let mut clips = vec![full];
    // Transform stack mirroring the CPU rasterizer. shortcut: this instanced-quad
    // backend has no per-instance rotation, so an active transform maps each quad
    // to the axis-aligned bounding box of its rotated self — content under a
    // rotation lands in the right region but is not truly rotated. upgrade: a
    // 2×3 per-instance transform applied to the quad's vertices in the shader.
    let mut tstack: Vec<[f32; 6]> = Vec::new();
    let mut cur = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
    let ident = |cur: &[f32; 6]| *cur == [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    // map a quad to its transformed axis-aligned bounds (identity = unchanged)
    let tf = |cur: &[f32; 6], x: f32, y: f32, qw: f32, qh: f32| -> (f32, f32, f32, f32) {
        if *cur == [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
            return (x, y, qw, qh);
        }
        let ap = |px: f32, py: f32| {
            (
                cur[0] * px + cur[2] * py + cur[4],
                cur[1] * px + cur[3] * py + cur[5],
            )
        };
        let pts = [ap(x, y), ap(x + qw, y), ap(x, y + qh), ap(x + qw, y + qh)];
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (px, py) in pts {
            x0 = x0.min(px);
            y0 = y0.min(py);
            x1 = x1.max(px);
            y1 = y1.max(py);
        }
        (x0, y0, x1 - x0, y1 - y0)
    };
    for cmd in cmds {
        let clip = *clips.last().unwrap();
        match cmd {
            DrawCmd::Fill { rect, color } => {
                let (x, y, qw, qh) = tf(&cur, rect.x, rect.y, rect.w, rect.h);
                v.push(Inst::plain(bounds(x, y, qw, qh, w, h, clip), col(*color)))
            }
            // True rounded fill under an identity transform: one quad over the
            // rect, with the fragment shader discarding pixels whose centre falls
            // outside the rounded shape (same `in_round_rect` test as the CPU, so
            // byte-exact). Under an active transform the SDF would be screen-space
            // and wouldn't match a rotated local shape, so fall back to the sharp
            // full-quad approximation there (shortcut; upgrade: transform the SDF).
            DrawCmd::RoundedFill {
                rect,
                color,
                radius,
            } => {
                if ident(&cur) {
                    v.push(Inst {
                        rect: bounds(rect.x, rect.y, rect.w, rect.h, w, h, clip),
                        color: col(*color),
                        shape: [1.0, *radius, 0.0, 0.0],
                        srect: [rect.x, rect.y, rect.w, rect.h],
                    });
                } else {
                    let (x, y, qw, qh) = tf(&cur, rect.x, rect.y, rect.w, rect.h);
                    v.push(Inst::plain(bounds(x, y, qw, qh, w, h, clip), col(*color)));
                }
            }
            DrawCmd::Border {
                rect,
                color,
                width,
                radius,
            } => {
                let c = col(*color);
                let bw = width.max(0.0);
                if ident(&cur) {
                    // one quad over the outer rect; the fragment keeps only the
                    // ring (inside the outer rounded rect, outside the inner one).
                    v.push(Inst {
                        rect: bounds(rect.x, rect.y, rect.w, rect.h, w, h, clip),
                        color: c,
                        shape: [2.0, *radius, bw, 0.0],
                        srect: [rect.x, rect.y, rect.w, rect.h],
                    });
                } else {
                    // shortcut: four sharp edge quads (top, bottom, left, right).
                    for (ex, ey, ew, eh) in [
                        (rect.x, rect.y, rect.w, bw),
                        (rect.x, rect.y + rect.h - bw, rect.w, bw),
                        (rect.x, rect.y, bw, rect.h),
                        (rect.x + rect.w - bw, rect.y, bw, rect.h),
                    ] {
                        let (x, y, qw, qh) = tf(&cur, ex, ey, ew, eh);
                        v.push(Inst::plain(bounds(x, y, qw, qh, w, h, clip), c));
                    }
                }
            }
            DrawCmd::Text {
                x,
                y,
                w: tw,
                h: th,
                content,
                color,
            } => {
                // one quad per lit glyph pixel — the SAME rects the CPU
                // rasterizer fills, so text is byte-exact (see text_pixels).
                let c = col(color.unwrap_or([200, 200, 210, 255]));
                for p in text_pixels(content, *x, *y, *tw, *th) {
                    let (qx, qy, qw, qh) = tf(&cur, p.x, p.y, p.w, p.h);
                    v.push(Inst::plain(bounds(qx, qy, qw, qh, w, h, clip), c));
                }
            }
            // shortcut: no texture-upload path yet, so an image is drawn as a
            // neutral placeholder quad. upgrade: upload the RGBA to a texture
            // and sample it in the fragment shader.
            DrawCmd::Image {
                x,
                y,
                w: iw,
                h: ih,
                scale,
                ..
            } => {
                let s = if *scale > 0.0 { *scale } else { 1.0 };
                let (qx, qy, qw, qh) = tf(&cur, *x, *y, *iw as f32 * s, *ih as f32 * s);
                v.push(Inst::plain(
                    bounds(qx, qy, qw, qh, w, h, clip),
                    col([180, 180, 190, 255]),
                ))
            }
            DrawCmd::PushClip { rect } => clips.push(intersect(clip, *rect)),
            DrawCmd::PushTransform { m } => {
                tstack.push(cur);
                // compose: cur ∘ m (apply m first, then the existing transform)
                let n = *m;
                cur = [
                    cur[0] * n[0] + cur[2] * n[1],
                    cur[1] * n[0] + cur[3] * n[1],
                    cur[0] * n[2] + cur[2] * n[3],
                    cur[1] * n[2] + cur[3] * n[3],
                    cur[0] * n[4] + cur[2] * n[5] + cur[4],
                    cur[1] * n[4] + cur[3] * n[5] + cur[5],
                ];
            }
            DrawCmd::PopTransform => {
                cur = tstack.pop().unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            }
            DrawCmd::PopClip => {
                if clips.len() > 1 {
                    clips.pop();
                }
            }
        }
    }
    v
}

fn inst_bytes(insts: &[Inst]) -> &[u8] {
    // Inst is repr(C) of plain f32s; reinterpret as bytes for upload.
    unsafe { std::slice::from_raw_parts(insts.as_ptr() as *const u8, std::mem::size_of_val(insts)) }
}

/// Render the draw commands on the GPU and return a `Pixmap` (RGBA8, tight).
pub fn render(cmds: &[DrawCmd], w: u32, h: u32, bg: Color) -> Pixmap {
    let rgba = pollster::block_on(render_async(cmds, w, h, bg));
    Pixmap { w, h, rgba }
}

async fn render_async(cmds: &[DrawCmd], w: u32, h: u32, bg: Color) -> Vec<u8> {
    let insts = instances(cmds, w, h, bg);

    let instance = wgpu::Instance::default();
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        })
        .await
        .expect("no suitable GPU adapter");
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor::default())
        .await
        .expect("no device");

    // Non-sRGB so fragment colors are stored unchanged (byte-exact readback).
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let size = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("target"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

    let (pipeline, bgl) = make_pipeline(&device, format);

    // uniform: canvas size (vec2<f32>, padded to 16 bytes)
    let canvas = [w as f32, h as f32, 0.0f32, 0.0f32];
    let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("canvas"),
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&ubuf, 0, bytemuck_cast(&canvas));

    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("bind"),
        layout: &bgl,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: ubuf.as_entire_binding(),
        }],
    });

    let inst_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("instances"),
        size: std::mem::size_of_val(&insts[..]) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&inst_buf, 0, inst_bytes(&insts));

    // readback: bytes_per_row must be 256-aligned
    let unpadded = w * 4;
    let align = 256;
    let padded = unpadded.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("rp"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(&pipeline);
        rp.set_bind_group(0, &bind, &[]);
        rp.set_vertex_buffer(0, inst_buf.slice(..));
        rp.draw(0..6, 0..insts.len() as u32);
    }
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        size,
    );
    queue.submit(Some(encoder.finish()));

    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).ok();
    rx.recv().unwrap().unwrap();
    let mapped = slice.get_mapped_range().unwrap();

    // strip row padding into a tight RGBA buffer
    let mut out = Vec::with_capacity((unpadded * h) as usize);
    for row in 0..h {
        let start = (row * padded) as usize;
        out.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    out
}

/// Build the instanced-quad pipeline for a target format, plus its bind-group
/// layout (binding 0 = the canvas-size uniform). Shared by the offscreen
/// readback path (`render_async`) and the on-surface path (`WindowRenderer`) so
/// the two can't drift. The vertex shader reads one `Inst` per instance.
fn make_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rects"),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("shader.wgsl"))),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Inst>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &[
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x4,
                        offset: 0,
                        shader_location: 0,
                    },
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x4,
                        offset: 16,
                        shader_location: 1,
                    },
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x4,
                        offset: 32,
                        shader_location: 2,
                    },
                    wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x4,
                        offset: 48,
                        shader_location: 3,
                    },
                ],
            })],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });
    (pipeline, bgl)
}

/// A live window renderer: paints Velora draw commands onto a visible wgpu
/// surface (the on-screen twin of the offscreen [`render`]). Surface *creation*
/// stays with the caller — pass anything `wgpu` accepts as a surface target
/// (e.g. an `Arc<winit::window::Window>`); see `examples/window.rs`.
///
/// It reuses the exact instanced-quad pipeline, shader and [`instances`] layout
/// of the offscreen path, so what shows on screen matches what `render` reads
/// back. One wgpu format difference: the surface's own format is used (sRGB if
/// that's all it offers), so a non-sRGB surface looks byte-identical to the
/// readback and an sRGB one only differs by the display gamma curve.
pub struct WindowRenderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
}

impl WindowRenderer {
    /// Create a renderer for `target` at the given surface size.
    pub async fn new(target: impl Into<wgpu::SurfaceTarget<'static>>, w: u32, h: u32) -> Self {
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(target).expect("create_surface");
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .expect("no suitable GPU adapter");
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .expect("no device");
        Self::from_parts(surface, &adapter, device, queue, w, h)
    }

    /// Build a renderer from an already-created surface + device. This is the
    /// shared tail of surface setup: pick a non-sRGB format (so u8 colors
    /// display as-is, matching the offscreen readback), configure, and build
    /// the pipeline. A platform whose surface needs the unsafe handoff — e.g.
    /// Android's `ANativeWindow`, which must supply a display handle and
    /// downlevel limits — creates the parts its own way, then calls this so it
    /// reuses the exact same pipeline and `draw` as desktop (byte-identical).
    pub fn from_parts(
        surface: wgpu::Surface<'static>,
        adapter: &wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        w: u32,
        h: u32,
    ) -> Self {
        let mut config = surface
            .get_default_config(adapter, w.max(1), h.max(1))
            .expect("surface unsupported by adapter");
        let caps = surface.get_capabilities(adapter);
        if let Some(f) = caps.formats.iter().find(|f| f.remove_srgb_suffix() == **f) {
            config.format = *f;
        }
        surface.configure(&device, &config);

        let (pipeline, bgl) = make_pipeline(&device, config.format);
        Self {
            surface,
            device,
            queue,
            config,
            pipeline,
            bgl,
        }
    }

    /// Reconfigure the surface after the window was resized.
    pub fn resize(&mut self, w: u32, h: u32) {
        if w > 0 && h > 0 {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// Paint one frame: the draw commands over a `bg` background, then present.
    pub fn draw(&mut self, cmds: &[DrawCmd], bg: Color) {
        let (w, h) = (self.config.width, self.config.height);
        let insts = instances(cmds, w, h, bg);

        let canvas = [w as f32, h as f32, 0.0f32, 0.0f32];
        let ubuf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("canvas"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&ubuf, 0, bytemuck_cast(&canvas));
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bind"),
            layout: &self.bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: ubuf.as_entire_binding(),
            }],
        });
        // shortcut: one fresh instance buffer per frame (the scenes are small).
        // upgrade: a persistent, grow-on-demand buffer when scenes get large.
        let inst_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: std::mem::size_of_val(&insts[..]) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&inst_buf, 0, inst_bytes(&insts));

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            // transient (timeout / outdated / lost) — skip this frame
            _ => return,
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rp"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(&self.pipeline);
            rp.set_bind_group(0, &bind, &[]);
            rp.set_vertex_buffer(0, inst_buf.slice(..));
            rp.draw(0..6, 0..insts.len() as u32);
        }
        self.queue.submit(Some(encoder.finish()));
        self.queue.present(frame);
    }
}

/// Minimal f32-array -> bytes (no bytemuck dep).
fn bytemuck_cast(a: &[f32; 4]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(a.as_ptr() as *const u8, 16) }
}
