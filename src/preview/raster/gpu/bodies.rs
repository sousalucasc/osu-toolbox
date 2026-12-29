//! Slider bodies on the GPU: each body has a texture of its box, into which
//! its capsules are drawn (deepest wins) only when the part shown changed.
//! The shape pipeline then colors it like any depth map.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui_renderer_wgpu::wgpu;

use super::super::body::Area;
use super::super::{Body, BodyPath};
use super::textures;

pub struct BodyTextures {
    entries: HashMap<*const BodyPath, Entry>,
}

struct Entry {
    /// Kept so that no other path can take its address while it is here.
    _path: Arc<BodyPath>,
    area: Area,
    drawn: Option<Drawn>,
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
    used: bool,
}

/// What the texture holds.
#[derive(Clone, Copy, PartialEq)]
struct Drawn {
    from: f32,
    to: f32,
    radius: f32,
    zoom: f32,
    offset: (f32, f32),
}

impl Drawn {
    fn of(body: &Body) -> Self {
        Self {
            from: body.from,
            to: body.to,
            radius: body.radius,
            zoom: body.zoom,
            offset: body.offset,
        }
    }
}

impl BodyTextures {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn start_picture(&mut self) {
        for entry in self.entries.values_mut() {
            entry.used = false;
        }
    }

    /// Gives the body a texture of `area`. `Some(true)` if its capsules must
    /// be drawn again, `None` if it is too big for the GPU.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        body: &Body,
        area: Area,
    ) -> Option<bool> {
        let largest = device.limits().max_texture_dimension_2d as usize;
        if area.width > largest || area.height > largest {
            return None;
        }
        let key = Arc::as_ptr(&body.path);
        let fits = self.entries.get(&key).is_some_and(|e| e.area == area);
        if !fits {
            let entry = Entry::new(device, layout, &body.path, area);
            self.entries.insert(key, entry);
        }
        let entry = self.entries.get_mut(&key)?;
        entry.used = true;
        let drawn = Drawn::of(body);
        let redraw = entry.drawn != Some(drawn);
        entry.drawn = Some(drawn);
        Some(redraw)
    }

    /// Frees the textures of bodies this picture did not draw.
    pub fn finish_picture(&mut self) {
        self.entries.retain(|_, entry| entry.used);
    }

    pub fn bind(&self, path: &Arc<BodyPath>) -> Option<&wgpu::BindGroup> {
        self.entries.get(&Arc::as_ptr(path)).map(|e| &e.bind)
    }

    pub fn view(&self, path: &Arc<BodyPath>) -> Option<&wgpu::TextureView> {
        self.entries.get(&Arc::as_ptr(path)).map(|e| &e.view)
    }
}

impl Entry {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        path: &Arc<BodyPath>,
        area: Area,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            texture_binding_view_dimension: None,
            label: Some("slider body"),
            size: wgpu::Extent3d {
                width: area.width as u32,
                height: area.height as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bind = textures::bind(device, layout, wgpu::BindingResource::TextureView(&view));
        Self {
            _path: path.clone(),
            area,
            drawn: None,
            view,
            bind,
            used: true,
        }
    }
}

/// Clears the body's texture and draws its capsules into it.
pub fn draw_capsules(
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    instances: &wgpu::Buffer,
    view: &wgpu::TextureView,
    capsules: Range<u32>,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("slider body"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
            depth_slice: None,
        })],
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_vertex_buffer(0, instances.slice(..));
    pass.draw(0..6, capsules);
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use super::super::batch::{Batch, Call};
    use super::super::pipelines::Pipelines;
    use super::*;
    use crate::preview::map::tests::demo_slider_points;
    use crate::preview::raster::{BodyCache, Draw, DEPTH_STEPS};

    /// wgpu's requests on a desktop resolve without waiting on anything else.
    fn block_on<F: Future>(future: F) -> F::Output {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
                return value;
            }
            std::thread::yield_now();
        }
    }

    fn gpu() -> (wgpu::Device, wgpu::Queue) {
        let instance = wgpu::Instance::default();
        let adapter = block_on(instance.request_adapter(&Default::default())).expect("a GPU");
        block_on(adapter.request_device(&Default::default())).expect("a device")
    }

    /// The depths the GPU draws for the body, as bytes, in its whole area.
    fn draw_on_gpu(device: &wgpu::Device, queue: &wgpu::Queue, body: Body) -> (Area, Vec<u8>) {
        let pipelines = Pipelines::new(device, wgpu::TextureFormat::Rgba8Unorm);
        let draws = [Draw::Body(body)];
        let batch = Batch::new(&draws);
        let Some(Call::Body { area, capsules, .. }) = batch.calls.first() else {
            panic!("a body");
        };
        let (area, capsules) = (*area, capsules.clone());
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (batch.floats.len() * 4) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let floats: Vec<u8> = batch.floats.iter().flat_map(|f| f.to_ne_bytes()).collect();
        queue.write_buffer(&instances, 0, &floats);

        let size = wgpu::Extent3d {
            width: area.width as u32,
            height: area.height as u32,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            texture_binding_view_dimension: None,
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let row_bytes = (area.width as u32).next_multiple_of(256);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row_bytes) * area.height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let view = texture.create_view(&Default::default());
        draw_capsules(
            &mut encoder,
            &pipelines.capsules,
            &instances,
            &view,
            capsules,
        );
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: None,
                },
            },
            size,
        );
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("mapped"));
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("done");
        let mapped = readback.get_mapped_range(..).expect("mapped");
        let mut depths = Vec::with_capacity(area.width * area.height);
        for row in mapped.chunks(row_bytes as usize) {
            depths.extend_from_slice(&row[..area.width]);
        }
        (area, depths)
    }

    /// `cargo test gpu_and_cpu_bodies_match -- --ignored`
    #[test]
    #[ignore = "needs a GPU"]
    fn gpu_and_cpu_bodies_match() {
        let (device, queue) = gpu();
        let path = Arc::new(BodyPath::new(demo_slider_points()));
        for to in [1.0, 0.5] {
            let body = || Body {
                path: path.clone(),
                from: 0.0,
                to,
                radius: 36.48 * 2.0,
                zoom: 2.0,
                offset: (-500.0, -150.0),
                colors: Box::new([[1.0; 4]; DEPTH_STEPS]),
            };
            let cpu = BodyCache::new().map_of(&body()).expect("a map");
            let (area, gpu) = draw_on_gpu(&device, &queue, body());
            let drawn = gpu.iter().filter(|d| **d > 0).count();
            assert!(drawn > 10_000, "only {drawn} pixels drawn");
            let mut off = 0;
            for (ix, gpu_depth) in gpu.iter().enumerate() {
                let x = (ix % area.width) as i32 + area.left - cpu.left;
                let y = (ix / area.width) as i32 + area.top - cpu.top;
                let inside = x >= 0
                    && y >= 0
                    && (x as usize) < cpu.width
                    && (y as usize) < cpu.depth.len() / cpu.width;
                let cpu_depth = if inside {
                    cpu.depth[y as usize * cpu.width + x as usize]
                } else {
                    0
                };
                if gpu_depth.abs_diff(cpu_depth) > 2 {
                    off += 1;
                }
            }
            assert_eq!(off, 0, "pixels off by more than 2/255 at to = {to}");
        }
    }
}
