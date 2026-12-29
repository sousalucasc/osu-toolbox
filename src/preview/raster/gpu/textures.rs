//! What the painter keeps on the GPU between pictures.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_renderer_wgpu::wgpu;

use super::super::{DepthMap, Texture};

/// Textures uploaded from something shared, by its address. Each keeps what it
/// came from, so nothing else can take that address while it is here.
pub struct Uploads<T> {
    entries: HashMap<*const T, (Arc<T>, wgpu::BindGroup)>,
}

impl<T> Uploads<T> {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn add_if_new(&mut self, source: &Arc<T>, upload: impl FnOnce(&T) -> wgpu::BindGroup) {
        self.entries
            .entry(Arc::as_ptr(source))
            .or_insert_with(|| (source.clone(), upload(source)));
    }

    pub fn get(&self, source: &Arc<T>) -> Option<&wgpu::BindGroup> {
        self.entries.get(&Arc::as_ptr(source)).map(|(_, bind)| bind)
    }

    /// Lets go of an old skin or size: what only this still holds.
    pub fn forget_unused(&mut self) {
        self.entries
            .retain(|_, (source, _)| Arc::strong_count(source) > 1);
    }
}

pub fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resource: wgpu::BindingResource,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource,
        }],
    })
}

pub fn bind_texture(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    texture: &wgpu::Texture,
) -> wgpu::BindGroup {
    let view = texture.create_view(&Default::default());
    bind(device, layout, wgpu::BindingResource::TextureView(&view))
}

/// The smaller copies are the CPU painter's own, so both look the same.
pub fn upload_image(device: &wgpu::Device, queue: &wgpu::Queue, image: &Texture) -> wgpu::Texture {
    let first = &image.levels[0];
    let texture = new_texture(
        device,
        (first.width as u32, first.height as u32),
        image.levels.len() as u32,
        wgpu::TextureFormat::Rgba8Unorm,
    );
    for (level, pixels) in image.levels.iter().enumerate() {
        write(
            queue,
            &texture,
            (level as u32, 0),
            (pixels.width as u32, pixels.height as u32),
            pixels.pixels.as_flattened(),
        );
    }
    texture
}

pub fn upload_map(device: &wgpu::Device, queue: &wgpu::Queue, map: &DepthMap) -> wgpu::Texture {
    let size = (map.width as u32, map.height() as u32);
    // Read as steps of 1/255, like the textures slider bodies are drawn into.
    let texture = new_texture(device, size, 1, wgpu::TextureFormat::R8Unorm);
    write(queue, &texture, (0, 0), size, &map.depth);
    texture
}

pub fn new_texture(
    device: &wgpu::Device,
    (width, height): (u32, u32),
    levels: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        texture_binding_view_dimension: None,
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// Writes whole rows of `data`, starting at the row `top`.
pub fn write(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    (level, top): (u32, u32),
    (width, height): (u32, u32),
    data: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: level,
            origin: wgpu::Origin3d { x: 0, y: top, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(data.len() as u32 / height),
            rows_per_image: None,
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}
