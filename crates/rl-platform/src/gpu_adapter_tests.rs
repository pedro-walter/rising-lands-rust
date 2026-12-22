//! The shader against the CPU blit, on a real adapter (skipped where there is none).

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
        render_offscreen(&mut core, 97, 61, &movie, ScaleMode::Fit) == cpu_reference(&movie, 97, 61, ScaleMode::Fit)
    );
    // A short pixel buffer is padded with index 0, not rejected.
    let short = Frame { pixels: &[5], w: 2, h: 1, palette: &pal, cursor: None };
    let out = render_offscreen(&mut core, 2, 1, &Source::Indexed(short), ScaleMode::Stretch);
    assert_eq!(out, [0x05fa23, 0x00ff00]);
}
