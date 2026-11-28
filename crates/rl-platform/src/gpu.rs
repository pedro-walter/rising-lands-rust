//! wgpu presenter: the indexed frame as an `R8Uint` texture, the palette as a 256x1 texture, the
//! lookup, cursor and scaling in one fragment shader (nearest, same integer maths as
//! [`crate::present::blit_xrgb`]).

use crate::present::{Rect, ScaleMode, Source, viewport};
use std::sync::Arc;

const SHADER: &str = r#"
struct U { vp: vec4<u32>, src: vec4<u32>, cur: vec4<i32> };
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var frame_tex: texture_2d<u32>;
@group(0) @binding(2) var palette_tex: texture_2d<f32>;
@group(0) @binding(3) var rgba_tex: texture_2d<f32>;
@group(0) @binding(4) var cursor_tex: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<u32>(pos.xy);
    if (p.x < u.vp.x || p.y < u.vp.y || p.x >= u.vp.x + u.vp.z || p.y >= u.vp.y + u.vp.w) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let s = ((p - u.vp.xy) * u.src.xy) / u.vp.zw;
    var c: vec4<f32>;
    if (u.src.z == 0u) {
        let idx = textureLoad(frame_tex, s, 0).r;
        c = textureLoad(palette_tex, vec2<u32>(idx, 0u), 0);
        let cp = vec2<i32>(s) - u.cur.xy;
        if (cp.x >= 0 && cp.y >= 0 && cp.x < u.cur.z && cp.y < u.cur.w) {
            let k = textureLoad(cursor_tex, cp, 0);
            c = vec4<f32>(mix(c.rgb, k.rgb, k.a), 1.0);
        }
    } else {
        c = textureLoad(rgba_tex, s, 0);
    }
    return vec4<f32>(c.rgb, 1.0);
}
"#;

struct Tex {
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
}

impl Tex {
    fn new(device: &wgpu::Device, label: &str, format: wgpu::TextureFormat, size: (u32, u32)) -> Tex {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        Tex { tex, view, size }
    }

    fn write(&self, queue: &wgpu::Queue, data: &[u8], bytes_per_px: u32) {
        let (w, h) = self.size;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * bytes_per_px), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    }
}

/// Device, pipeline and textures; renders into any view of `target_format`.
pub(crate) struct GpuCore {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    frame: Tex,
    palette: Tex,
    rgba: Tex,
    cursor: Tex,
    bind: Option<wgpu::BindGroup>,
    scratch: Vec<u8>,
}

impl GpuCore {
    pub(crate) fn new(device: wgpu::Device, queue: wgpu::Queue, target_format: wgpu::TextureFormat) -> GpuCore {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rl-present"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let tex_entry = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let float = wgpu::TextureSampleType::Float { filterable: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rl-present"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(1, wgpu::TextureSampleType::Uint),
                tex_entry(2, float),
                tex_entry(3, float),
                tex_entry(4, float),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rl-present"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rl-present"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rl-present"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let rgba8 = wgpu::TextureFormat::Rgba8Unorm;
        let frame = Tex::new(&device, "frame", wgpu::TextureFormat::R8Uint, (1, 1));
        let palette = Tex::new(&device, "palette", rgba8, (256, 1));
        let rgba = Tex::new(&device, "rgba", rgba8, (1, 1));
        let cursor = Tex::new(&device, "cursor", rgba8, (1, 1));
        GpuCore {
            device,
            queue,
            pipeline,
            layout,
            uniform,
            frame,
            palette,
            rgba,
            cursor,
            bind: None,
            scratch: Vec::new(),
        }
    }

    /// Replaces `slot` with a texture of `size` if it differs, invalidating the bind group.
    fn ensure(&mut self, which: u8, size: (u32, u32)) {
        let (slot, format, label) = match which {
            0 => (&mut self.frame, wgpu::TextureFormat::R8Uint, "frame"),
            1 => (&mut self.rgba, wgpu::TextureFormat::Rgba8Unorm, "rgba"),
            _ => (&mut self.cursor, wgpu::TextureFormat::Rgba8Unorm, "cursor"),
        };
        if slot.size != size {
            *slot = Tex::new(&self.device, label, format, size);
            self.bind = None;
        }
    }

    /// Uploads `src` and records a draw of it, scaled by `mode`, into `target` (`tw x th`).
    pub(crate) fn render(&mut self, target: &wgpu::TextureView, tw: u32, th: u32, src: &Source<'_>, mode: ScaleMode) {
        let (sw, sh) = src.size();
        let vp = viewport(sw, sh, tw, th, mode);
        let mut cur = [0i32; 4];
        let mode_id: u32 = match src {
            Source::Indexed(f) => {
                self.ensure(0, (sw, sh));
                let n = sw as usize * sh as usize;
                if f.pixels.len() >= n {
                    self.frame.write(&self.queue, &f.pixels[..n], 1);
                } else {
                    self.scratch.clear();
                    self.scratch.extend_from_slice(f.pixels);
                    self.scratch.resize(n, 0);
                    self.frame.write(&self.queue, &self.scratch, 1);
                }
                self.scratch.clear();
                for c in f.palette {
                    self.scratch.extend_from_slice(&[c[0], c[1], c[2], 255]);
                }
                self.palette.write(&self.queue, &self.scratch, 4);
                if let Some(s) = f.cursor.filter(|s| s.w > 0 && s.h > 0 && s.rgba.len() >= (s.w * s.h * 4) as usize) {
                    self.ensure(2, (s.w, s.h));
                    self.cursor.write(&self.queue, &s.rgba[..(s.w * s.h * 4) as usize], 4);
                    cur = [s.x, s.y, s.w as i32, s.h as i32];
                }
                0
            }
            Source::Rgb(_) => {
                self.ensure(1, (sw, sh));
                src.to_rgba_into(&mut self.scratch);
                self.rgba.write(&self.queue, &self.scratch, 4);
                1
            }
        };
        let Rect { x, y, w, h } = vp;
        let mut u = [0u8; 48];
        let words: [u32; 12] =
            [x, y, w, h, sw, sh, mode_id, 0, cur[0] as u32, cur[1] as u32, cur[2] as u32, cur[3] as u32];
        for (i, v) in words.iter().enumerate() {
            u[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        self.queue.write_buffer(&self.uniform, 0, &u);
        if self.bind.is_none() {
            let entries = [
                wgpu::BindGroupEntry { binding: 0, resource: self.uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.frame.view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&self.palette.view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.rgba.view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&self.cursor.view) },
            ];
            self.bind = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("rl-present"),
                layout: &self.layout,
                entries: &entries,
            }));
        }
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rl-present") });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rl-present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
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
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, self.bind.as_ref(), &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
    }
}

/// Presents to a window surface through [`GpuCore`].
pub(crate) struct GpuPresenter {
    core: GpuCore,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    view_format: wgpu::TextureFormat,
    /// Adapter name and backend, for the log line.
    pub(crate) info: String,
}

impl GpuPresenter {
    /// Fails (so the caller falls back to softbuffer) when no adapter or device is available.
    pub(crate) fn new(window: Arc<winit::window::Window>) -> Result<GpuPresenter, String> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(window.clone())));
        let surface = instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("rl-platform"),
            required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("surface not supported by the adapter")?;
        // Palette bytes go out unchanged: render through a non-sRGB view.
        let caps = surface.get_capabilities(&adapter);
        config.format = caps.formats.iter().copied().find(|f| !f.is_srgb()).unwrap_or(config.format);
        let view_format = config.format.remove_srgb_suffix();
        if view_format != config.format {
            config.view_formats = vec![view_format];
        }
        // Mailbox does not block the event loop on vsync; FIFO (always there) does, and the loop
        // catches up on ticks instead.
        config.present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::AutoVsync
        };
        surface.configure(&device, &config);
        let ai = adapter.get_info();
        let info = format!("{} ({:?})", ai.name, ai.backend);
        Ok(GpuPresenter { core: GpuCore::new(device, queue, view_format), surface, config, view_format, info })
    }

    pub(crate) fn resize(&mut self, w: u32, h: u32) {
        if w > 0 && h > 0 && (w, h) != (self.config.width, self.config.height) {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.core.device, &self.config);
        }
    }

    /// Draws `src` into a `w` x `h` surface (the window's current size; skipped when either is 0).
    pub(crate) fn present(&mut self, src: &Source<'_>, mode: ScaleMode, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        self.resize(w, h);
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                // Reconfigure at the size given now; the next present draws.
                (self.config.width, self.config.height) = (w, h);
                self.surface.configure(&self.core.device, &self.config);
                return;
            }
            _ => return,
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor { format: Some(self.view_format), ..Default::default() });
        self.core.render(&view, self.config.width, self.config.height, src, mode);
        self.core.queue.present(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{Frame, RgbFrame, Sprite};
    use crate::present::blit_xrgb;

    /// A device without a surface, or `None` where the machine has no adapter (most CI runners).
    fn headless_device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .ok()
    }

    fn render_offscreen(core: &mut GpuCore, tw: u32, th: u32, src: &Source<'_>, mode: ScaleMode) -> Vec<u32> {
        let target = core.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: tw, height: th, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        core.render(&target.create_view(&Default::default()), tw, th, src, mode);
        let row = (tw * 4).div_ceil(256) * 256;
        let buf = core.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * th),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = core.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(th) },
            },
            wgpu::Extent3d { width: tw, height: th, depth_or_array_layers: 1 },
        );
        core.queue.submit([enc.finish()]);
        buf.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
        core.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = buf.get_mapped_range(..).unwrap();
        let mut out = Vec::with_capacity((tw * th) as usize);
        for y in 0..th as usize {
            for p in data[y * row as usize..][..tw as usize * 4].as_chunks::<4>().0 {
                out.push((u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2]));
            }
        }
        out
    }

    fn cpu_reference(src: &Source<'_>, tw: u32, th: u32, mode: ScaleMode) -> Vec<u32> {
        let (sw, sh) = src.size();
        let mut rgba = Vec::new();
        src.to_rgba_into(&mut rgba);
        let mut out = vec![0; (tw * th) as usize];
        blit_xrgb(&rgba, sw, sh, &mut out, tw, th, viewport(sw, sh, tw, th, mode));
        out
    }

    /// The shader and the softbuffer blit must agree pixel for pixel (opaque cursor; partial alpha
    /// may round differently).
    #[test]
    fn gpu_matches_cpu_blit_when_an_adapter_exists() {
        let Some((device, queue)) = headless_device() else {
            eprintln!("no wgpu adapter; skipping the GPU comparison");
            return;
        };
        let mut core = GpuCore::new(device, queue, wgpu::TextureFormat::Rgba8Unorm);
        let mut pal = [[0u8; 3]; 256];
        for (i, c) in pal.iter_mut().enumerate() {
            *c = [i as u8, (255 - i) as u8, (i * 7) as u8];
        }
        let cursor = [[255u8, 255, 255, 255], [0, 0, 0, 0]].concat().repeat(8);
        for (sw, sh) in [(800u32, 600u32), (640, 480), (37, 23)] {
            let px: Vec<u8> = (0..sw * sh).map(|i| ((i % sw) ^ (i / sw)) as u8).collect();
            let f = Frame {
                pixels: &px,
                w: sw,
                h: sh,
                palette: &pal,
                cursor: Some(Sprite { rgba: &cursor, w: 4, h: 4, x: -1, y: 3 }),
            };
            for (tw, th, mode) in
                [(1000, 700, ScaleMode::Fit), (1700, 1250, ScaleMode::Integer), (333, 777, ScaleMode::Stretch)]
            {
                let src = Source::Indexed(f);
                let gpu = render_offscreen(&mut core, tw, th, &src, mode);
                assert!(gpu == cpu_reference(&src, tw, th, mode), "{sw}x{sh} -> {tw}x{th} {mode:?}");
            }
        }
        let rgb: Vec<u8> = (0..30 * 20 * 3).map(|i| (i * 13) as u8).collect();
        let movie = Source::Rgb(RgbFrame { rgb: &rgb, w: 30, h: 20 });
        assert!(
            render_offscreen(&mut core, 97, 61, &movie, ScaleMode::Fit)
                == cpu_reference(&movie, 97, 61, ScaleMode::Fit)
        );
        // A short pixel buffer is padded with index 0, not rejected.
        let short = Frame { pixels: &[5], w: 2, h: 1, palette: &pal, cursor: None };
        let out = render_offscreen(&mut core, 2, 1, &Source::Indexed(short), ScaleMode::Stretch);
        assert_eq!(out, [0x05fa23, 0x00ff00]);
    }
}
