//! The same picture as [`super::render`], drawn on the GPU into a texture
//! that GPUI puts on screen. Linux only: there GPUI draws with wgpu.
//!
//! Colors are blended as stored (not in linear light), like the CPU painter.

mod batch;
mod bodies;
mod pipelines;
mod textures;

use std::error::Error;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::{size, Bounds, DevicePixels, Pixels, Window};
use gpui_renderer_wgpu::{wgpu, wgpu_context, WgpuContext, WgpuDynamicTexture};

use self::batch::{Batch, Call, MAX_SHAPES};
use self::bodies::BodyTextures;
use self::pipelines::Pipelines;
use self::textures::Uploads;
use super::{BodyPath, Color, DepthColors, DepthMap, Draw, Texture, DEPTH_STEPS};

/// Room for the sprites of a usual picture; a fuller one gets a larger buffer.
const FIRST_INSTANCE_BYTES: u64 = 1 << 14;

pub struct Painter {
    context: WgpuContext,
    pipelines: Pipelines,
    target_size: wgpu::Buffer,
    target_bind: wgpu::BindGroup,
    /// A row of [`DEPTH_STEPS`] colors for each shape or slider body on screen.
    colors: wgpu::Texture,
    colors_bind: wgpu::BindGroup,
    /// What each row of `colors` holds, to write only the ones that change.
    color_rows: Vec<Option<DepthColors>>,
    instances: wgpu::Buffer,
    /// Reused at every picture to hand the GPU numbers as bytes.
    scratch: Vec<u8>,
    images: Uploads<Texture>,
    maps: Uploads<DepthMap>,
    bodies: BodyTextures,
    target: Option<((usize, usize), WgpuDynamicTexture)>,
}

impl Painter {
    /// `None` where GPUI does not draw with wgpu, such as in tests, and while
    /// its GPU is gone.
    pub fn new() -> Option<Self> {
        let context = wgpu_context().filter(|context| !context.device_lost())?;
        let device = &context.device;
        let pipelines = Pipelines::new(device, context.color_texture_format());
        let target_size = new_buffer(device, 16, wgpu::BufferUsages::UNIFORM);
        let target_bind = textures::bind(
            device,
            &pipelines.target_layout,
            target_size.as_entire_binding(),
        );
        let colors = textures::new_texture(
            device,
            (DEPTH_STEPS as u32, MAX_SHAPES),
            1,
            wgpu::TextureFormat::Rgba32Float,
        );
        let colors_bind = textures::bind_texture(device, &pipelines.colors_layout, &colors);
        let instances = new_buffer(device, FIRST_INSTANCE_BYTES, wgpu::BufferUsages::VERTEX);
        Some(Self {
            pipelines,
            target_size,
            target_bind,
            colors,
            colors_bind,
            color_rows: vec![None; MAX_SHAPES as usize],
            instances,
            scratch: Vec::new(),
            images: Uploads::new(),
            maps: Uploads::new(),
            bodies: BodyTextures::new(),
            target: None,
            context,
        })
    }

    /// Whether the GPU went away, and with it everything here.
    pub fn is_lost(&self) -> bool {
        self.context.device_lost()
    }

    /// The size of the picture drawn last.
    pub fn size(&self) -> Option<(usize, usize)> {
        self.target.as_ref().map(|(size, _)| *size)
    }

    /// Draws into the texture that [`Self::paint`] shows. Outside of GPUI's
    /// own drawing, this presents the new picture without redrawing the window.
    pub fn render(
        &mut self,
        window: &mut Window,
        size: (usize, usize),
        background: Color,
        draws: &[Draw],
    ) -> Result<(), Box<dyn Error>> {
        self.fit_target(size)?;
        let batch = Batch::new(draws);
        let redraws = self.upload(size, &batch);
        let Some((_, target)) = &self.target else {
            return Ok(());
        };
        target.render(window, |view| {
            self.submit(view, background, &batch.calls, &redraws);
            Ok(())
        })?;
        Ok(())
    }

    /// Puts the picture on screen. To be called while GPUI paints.
    pub fn paint(&self, window: &mut Window, bounds: Bounds<Pixels>) -> Result<(), Box<dyn Error>> {
        if let Some((_, target)) = &self.target {
            target.paint(window, bounds)?;
        }
        Ok(())
    }

    fn fit_target(&mut self, wanted: (usize, usize)) -> Result<(), Box<dyn Error>> {
        if self.size() != Some(wanted) {
            let (width, height) = (DevicePixels(wanted.0 as i32), DevicePixels(wanted.1 as i32));
            let texture = self.context.create_dynamic_texture(size(width, height))?;
            self.target = Some((wanted, texture));
        }
        Ok(())
    }

    /// Sends the GPU what the calls of this picture read. Returns the bodies
    /// whose capsules must be drawn again, with their instances.
    fn upload<'a>(
        &mut self,
        (width, height): (usize, usize),
        batch: &Batch<'a>,
    ) -> Vec<(&'a Arc<BodyPath>, Range<u32>)> {
        // Handles, so that the painter's own methods can be called below.
        let (device, queue) = (self.context.device.clone(), self.context.queue.clone());
        let (device, queue) = (&device, &queue);
        let target_size = [width as f32, height as f32, 0.0, 0.0];
        let target_size = bytes(&mut self.scratch, &target_size);
        queue.write_buffer(&self.target_size, 0, target_size);
        self.images.forget_unused();
        self.maps.forget_unused();
        self.bodies.start_picture();
        let mut redraws = Vec::new();

        for call in &batch.calls {
            match call {
                Call::Sprites { image, .. } => self.images.add_if_new(image, |image| {
                    let texture = textures::upload_image(device, queue, image);
                    textures::bind_texture(device, &self.pipelines.image_layout, &texture)
                }),
                Call::Shape {
                    map, colors, row, ..
                } => {
                    self.maps.add_if_new(map, |map| {
                        let texture = textures::upload_map(device, queue, map);
                        textures::bind_texture(device, &self.pipelines.depth_layout, &texture)
                    });
                    self.write_colors(*row, colors);
                }
                Call::Body {
                    body,
                    area,
                    row,
                    capsules,
                    ..
                } => {
                    let layout = &self.pipelines.depth_layout;
                    if self.bodies.prepare(device, layout, body, *area) == Some(true) {
                        redraws.push((&body.path, capsules.clone()));
                    }
                    self.write_colors(*row, &body.colors);
                }
            }
        }
        self.bodies.finish_picture();

        let instances = bytes(&mut self.scratch, &batch.floats);
        let needed = instances.len() as u64;
        if needed > self.instances.size() {
            let room = needed.next_power_of_two();
            self.instances = new_buffer(device, room, wgpu::BufferUsages::VERTEX);
        }
        queue.write_buffer(&self.instances, 0, instances);
        redraws
    }

    /// Writes the row only if it holds other colors.
    fn write_colors(&mut self, row: u32, colors: &DepthColors) {
        let written = &mut self.color_rows[row as usize];
        if written.as_ref() == Some(colors) {
            return;
        }
        let data = bytes(&mut self.scratch, colors.as_flattened());
        let size = (DEPTH_STEPS as u32, 1);
        textures::write(&self.context.queue, &self.colors, (0, row), size, data);
        *written = Some(*colors);
    }

    fn submit(
        &self,
        view: &wgpu::TextureView,
        background: Color,
        calls: &[Call],
        redraws: &[(&Arc<BodyPath>, Range<u32>)],
    ) {
        let mut encoder = self
            .context
            .device
            .create_command_encoder(&Default::default());
        for (path, capsules) in redraws {
            if let Some(body) = self.bodies.view(path) {
                let pipeline = &self.pipelines.capsules;
                let capsules = capsules.clone();
                bodies::draw_capsules(&mut encoder, pipeline, &self.instances, body, capsules);
            }
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("skin preview"),
            color_attachments: &[Some(clear_to(view, background))],
            ..Default::default()
        });
        pass.set_vertex_buffer(0, self.instances.slice(..));
        for call in calls {
            self.draw_call(&mut pass, call);
        }
        drop(pass);
        self.context.queue.submit([encoder.finish()]);
    }

    fn draw_call(&self, pass: &mut wgpu::RenderPass, call: &Call) {
        match call {
            Call::Sprites { image, instances } => {
                let Some(image) = self.images.get(image) else {
                    return;
                };
                pass.set_pipeline(&self.pipelines.sprites);
                pass.set_bind_group(0, &self.target_bind, &[]);
                pass.set_bind_group(1, image, &[]);
                pass.draw(0..6, instances.clone());
            }
            Call::Shape { map, instance, .. } => {
                let Some(map) = self.maps.get(map) else {
                    return;
                };
                pass.set_pipeline(&self.pipelines.shapes);
                pass.set_bind_group(0, &self.target_bind, &[]);
                pass.set_bind_group(1, map, &[]);
                pass.set_bind_group(2, &self.colors_bind, &[]);
                pass.draw(0..6, *instance..*instance + 1);
            }
            Call::Body { body, instance, .. } => {
                let Some(depths) = self.bodies.bind(&body.path) else {
                    return;
                };
                pass.set_pipeline(&self.pipelines.shapes);
                pass.set_bind_group(0, &self.target_bind, &[]);
                pass.set_bind_group(1, depths, &[]);
                pass.set_bind_group(2, &self.colors_bind, &[]);
                pass.draw(0..6, *instance..*instance + 1);
            }
        }
    }
}

fn clear_to(view: &wgpu::TextureView, color: Color) -> wgpu::RenderPassColorAttachment<'_> {
    let [r, g, b] = color.map(f64::from);
    wgpu::RenderPassColorAttachment {
        view,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }),
            store: wgpu::StoreOp::Store,
        },
        depth_slice: None,
    }
}

/// A buffer that can be written again at every picture.
fn new_buffer(device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The numbers as the GPU reads them, written over what `scratch` held.
fn bytes<'a>(scratch: &'a mut Vec<u8>, floats: &[f32]) -> &'a [u8] {
    scratch.resize(size_of_val(floats), 0);
    for (out, float) in scratch.as_chunks_mut().0.iter_mut().zip(floats) {
        *out = float.to_ne_bytes();
    }
    scratch
}
