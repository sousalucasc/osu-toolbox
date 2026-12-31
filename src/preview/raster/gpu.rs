//! The same picture as [`super::render`], drawn on the GPU into a texture
//! that [`presenter`] shows in the window, in the way of each system.
//!
//! Colors are blended as stored (not in linear light), like the CPU painter.

mod batch;
mod bodies;
mod pipelines;
#[cfg_attr(target_os = "linux", path = "gpu/presenter/linux.rs")]
#[cfg_attr(windows, path = "gpu/presenter/windows.rs")]
mod presenter;
#[cfg(test)]
mod test_gpu;
mod textures;

use std::error::Error;
use std::ops::Range;
use std::sync::Arc;

#[cfg(windows)]
use ::wgpu;
use gpui_kit::{Bounds, CompositionSurfaceId, Pixels, Window};
// The one GPUI draws with, as its device has to be shared.
#[cfg(target_os = "linux")]
use gpui_renderer_wgpu::wgpu;

use self::batch::{Batch, Call, MAX_SHAPES};
use self::bodies::BodyTextures;
use self::pipelines::Pipelines;
use self::presenter::Presenter;
use self::textures::Uploads;
use super::{BodyPath, Color, DepthColors, Draw, Texture, DEPTH_STEPS};

/// Room for the sprites of a usual picture; a fuller one gets a larger buffer.
const FIRST_INSTANCE_BYTES: u64 = 1 << 14;

pub enum GpuSetup<T> {
    Ready(T),
    /// It is being opened. To be asked again at the next picture.
    // Linux borrows the GPU that GPUI already opened, so it never waits.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Opening,
    Unavailable,
}

pub struct Painter {
    presenter: Presenter,
    pipelines: Pipelines,
    target_size: wgpu::Buffer,
    target_bind: wgpu::BindGroup,
    /// A row of [`DEPTH_STEPS`] colors for each slider body on screen.
    colors: wgpu::Texture,
    colors_bind: wgpu::BindGroup,
    /// What each row of `colors` holds, to write only the ones that change.
    color_rows: Vec<Option<DepthColors>>,
    instances: wgpu::Buffer,
    /// Reused at every picture to hand the GPU numbers as bytes.
    scratch: Vec<u8>,
    images: Uploads<Texture>,
    bodies: BodyTextures,
}

impl Painter {
    /// Fails where the picture can't be shown in the window, such as in tests,
    /// and while the GPU is gone.
    pub fn new(window: &Window) -> GpuSetup<Self> {
        let (presenter, pipelines) = match Presenter::open(window) {
            GpuSetup::Ready(opened) => opened,
            GpuSetup::Opening => return GpuSetup::Opening,
            GpuSetup::Unavailable => return GpuSetup::Unavailable,
        };
        let device = presenter.device();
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
        GpuSetup::Ready(Self {
            pipelines,
            target_size,
            target_bind,
            colors,
            colors_bind,
            color_rows: vec![None; MAX_SHAPES as usize],
            instances,
            scratch: Vec::new(),
            images: Uploads::new(),
            bodies: BodyTextures::new(),
            presenter,
        })
    }

    /// Whether the GPU went away, and with it everything here.
    pub fn is_lost(&self) -> bool {
        self.presenter.is_lost()
    }

    /// The size of the picture drawn last.
    pub fn size(&self) -> Option<(usize, usize)> {
        self.presenter.size()
    }

    /// The layer of the window that is over the picture. `None` where the
    /// picture is painted like anything else.
    pub fn overlay_layer(&self) -> Option<CompositionSurfaceId> {
        self.presenter.overlay_layer()
    }

    /// Takes the picture off the window at once, until the next one.
    pub fn hide(&self) {
        self.presenter.hide();
    }

    /// Lets go of what the window keeps for the picture, until the next one.
    /// Dropping the painter can't do this: it takes the window.
    pub fn remove_from_window(&mut self, window: &Window) {
        self.presenter.remove_from_window(window);
    }

    /// Draws the picture that [`Self::place`] puts in its place. Outside of
    /// GPUI's own drawing, this shows it without redrawing the window.
    /// `corner` is the radius of its corners, where GPUI can't round them.
    pub fn render(
        &mut self,
        window: &mut Window,
        size: (usize, usize),
        corner: f32,
        background: Color,
        draws: &[Draw],
    ) -> Result<(), Box<dyn Error>> {
        let batch = Batch::new(draws);
        let redraws = self.upload(size, corner, &batch);
        let (device, queue) = (
            self.presenter.device().clone(),
            self.presenter.queue().clone(),
        );
        let picture = Picture {
            pipelines: &self.pipelines,
            target_bind: &self.target_bind,
            colors_bind: &self.colors_bind,
            instances: &self.instances,
            images: &self.images,
            bodies: &self.bodies,
        };
        self.presenter.draw(window, size, |view| {
            let mut encoder = device.create_command_encoder(&Default::default());
            picture.encode(&mut encoder, view, background, &batch.calls, &redraws);
            queue.submit([encoder.finish()]);
        })
    }

    /// Puts the picture on screen. To be called while GPUI paints.
    pub fn place(
        &mut self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
    ) -> Result<(), Box<dyn Error>> {
        self.presenter.place(window, bounds)
    }

    /// Sends the GPU what the calls of this picture read. Returns the bodies
    /// whose capsules must be drawn again, with their instances.
    fn upload<'a>(
        &mut self,
        (width, height): (usize, usize),
        corner: f32,
        batch: &Batch<'a>,
    ) -> Vec<(&'a Arc<BodyPath>, Range<u32>)> {
        // Handles, so that the painter's own methods can be called below.
        let (device, queue) = (
            self.presenter.device().clone(),
            self.presenter.queue().clone(),
        );
        let (device, queue) = (&device, &queue);
        let target_size = [width as f32, height as f32, corner, 0.0];
        let target_size = bytes(&mut self.scratch, &target_size);
        queue.write_buffer(&self.target_size, 0, target_size);
        self.images.forget_unused();
        self.bodies.start_picture();
        let mut redraws = Vec::new();

        for call in &batch.calls {
            match call {
                Call::Sprites { image, .. } => self.images.add_if_new(image, |image| {
                    let texture = textures::upload_image(device, queue, image);
                    textures::bind_texture(device, &self.pipelines.image_layout, &texture)
                }),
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
        textures::write(self.presenter.queue(), &self.colors, (0, row), size, data);
        *written = Some(*colors);
    }
}

/// What the calls of a picture draw with.
struct Picture<'a> {
    pipelines: &'a Pipelines,
    target_bind: &'a wgpu::BindGroup,
    colors_bind: &'a wgpu::BindGroup,
    instances: &'a wgpu::Buffer,
    images: &'a Uploads<Texture>,
    bodies: &'a BodyTextures,
}

impl Picture<'_> {
    fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        background: Color,
        calls: &[Call],
        redraws: &[(&Arc<BodyPath>, Range<u32>)],
    ) {
        for (path, capsules) in redraws {
            if let Some(body) = self.bodies.view(path) {
                let pipeline = &self.pipelines.capsules;
                let capsules = capsules.clone();
                bodies::draw_capsules(encoder, pipeline, self.instances, body, capsules);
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
        cut_corners(&mut pass, self.pipelines, self.target_bind);
    }

    fn draw_call(&self, pass: &mut wgpu::RenderPass, call: &Call) {
        match call {
            Call::Sprites { image, instances } => {
                let Some(image) = self.images.get(image) else {
                    return;
                };
                pass.set_pipeline(&self.pipelines.sprites);
                pass.set_bind_group(0, self.target_bind, &[]);
                pass.set_bind_group(1, image, &[]);
                pass.draw(0..6, instances.clone());
            }
            Call::Body { body, instance, .. } => {
                let Some(depths) = self.bodies.bind(&body.path) else {
                    return;
                };
                pass.set_pipeline(&self.pipelines.shapes);
                pass.set_bind_group(0, self.target_bind, &[]);
                pass.set_bind_group(1, depths, &[]);
                pass.set_bind_group(2, self.colors_bind, &[]);
                pass.draw(0..6, *instance..*instance + 1);
            }
        }
    }
}

/// Where GPUI cuts them itself, there is no pipeline for it.
fn cut_corners(pass: &mut wgpu::RenderPass, pipelines: &Pipelines, target_bind: &wgpu::BindGroup) {
    if let Some(corners) = &pipelines.corners {
        pass.set_pipeline(corners);
        pass.set_bind_group(0, target_bind, &[]);
        pass.draw(0..6, 0..1);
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

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: usize = 32;

    /// How opaque each pixel of a full square is once its corners are cut.
    fn cut_square(corner: f32) -> Vec<u8> {
        let (device, queue) = test_gpu::open();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let pipelines = Pipelines::new(&device, format, true);
        let target_size = new_buffer(&device, 16, wgpu::BufferUsages::UNIFORM);
        let side = SIDE as f32;
        let mut scratch = Vec::new();
        let floats = bytes(&mut scratch, &[side, side, corner, 0.0]);
        queue.write_buffer(&target_size, 0, floats);
        let resource = target_size.as_entire_binding();
        let bind = textures::bind(&device, &pipelines.target_layout, resource);
        // Every pipeline here wants one, even if this one reads nothing from it.
        let instances = new_buffer(&device, FIRST_INSTANCE_BYTES, wgpu::BufferUsages::VERTEX);
        let size = (SIDE, SIDE);
        let pixels = test_gpu::pixels_of((&device, &queue), format, size, |encoder, view| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(clear_to(view, [1.0; 3]))],
                ..Default::default()
            });
            pass.set_vertex_buffer(0, instances.slice(..));
            cut_corners(&mut pass, &pipelines, &bind);
        });
        pixels.chunks(4).map(|pixel| pixel[3]).collect()
    }

    /// `cargo test corners -- --ignored`
    #[test]
    #[ignore = "needs a GPU"]
    fn only_the_corners_are_cut() {
        let alpha = cut_square(8.0);
        let last = SIDE - 1;
        for corner in [0, last, last * SIDE, last * SIDE + last] {
            assert_eq!(alpha[corner], 0);
        }
        let (middle, top_edge) = (SIDE / 2 * SIDE + SIDE / 2, SIDE / 2);
        assert_eq!((alpha[middle], alpha[top_edge]), (255, 255));
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn corners_of_no_radius_cut_nothing() {
        assert!(cut_square(0.0).iter().all(|alpha| *alpha == 255));
    }
}
