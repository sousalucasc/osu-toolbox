//! GPUI draws Linux with wgpu too, so the picture is a texture of its own
//! device, which it paints like any other image.

use std::error::Error;

use gpui_kit::{size, Bounds, CompositionSurfaceId, DevicePixels, Pixels, Window};
use gpui_renderer_wgpu::{wgpu, wgpu_context, WgpuContext, WgpuDynamicTexture};

use super::super::pipelines::Pipelines;
use super::super::GpuSetup;

/// GPUI cuts what it paints to the rounded box around it.
const CUTS_CORNERS: bool = false;

pub struct Presenter {
    context: WgpuContext,
    target: Option<((usize, usize), WgpuDynamicTexture)>,
}

impl Presenter {
    /// Fails where GPUI does not draw with wgpu, such as in tests, and while
    /// its GPU is gone.
    pub fn open(_: &Window) -> GpuSetup<(Self, Pipelines)> {
        let Some(context) = wgpu_context().filter(|context| !context.device_lost()) else {
            return GpuSetup::Unavailable;
        };
        let pipelines = Pipelines::new(
            &context.device,
            context.color_texture_format(),
            CUTS_CORNERS,
        );
        let target = None;
        GpuSetup::Ready((Self { context, target }, pipelines))
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.context.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.context.queue
    }

    pub fn is_lost(&self) -> bool {
        self.context.device_lost()
    }

    /// The size of the picture drawn last.
    pub fn size(&self) -> Option<(usize, usize)> {
        self.target.as_ref().map(|(size, _)| *size)
    }

    /// Shows what `draw` draws. Outside of GPUI's own drawing, this presents
    /// the new picture without redrawing the window.
    pub fn draw(
        &mut self,
        window: &mut Window,
        wanted: (usize, usize),
        draw: impl FnOnce(&wgpu::TextureView),
    ) -> Result<(), Box<dyn Error>> {
        if self.size() != Some(wanted) {
            let (width, height) = (DevicePixels(wanted.0 as i32), DevicePixels(wanted.1 as i32));
            let texture = self.context.create_dynamic_texture(size(width, height))?;
            self.target = Some((wanted, texture));
        }
        if let Some((_, target)) = &self.target {
            target.render(window, |view| {
                draw(view);
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Puts the picture in its place. To be called while GPUI paints.
    pub fn place(
        &mut self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
    ) -> Result<(), Box<dyn Error>> {
        if let Some((_, target)) = &self.target {
            target.paint(window, bounds)?;
        }
        Ok(())
    }

    /// Whatever is painted after the picture is over it.
    pub fn overlay_layer(&self) -> Option<CompositionSurfaceId> {
        None
    }

    /// The picture is one of GPUI's own images, gone when it isn't painted.
    pub fn hide(&self) {}

    pub fn remove_from_window(&mut self, _: &Window) {}
}
