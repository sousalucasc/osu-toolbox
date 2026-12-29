//! The two ways the GPU draws: a sprite and a slider body.

use gpui_renderer_wgpu::wgpu;

use super::batch::INSTANCE_FLOATS;

pub struct Pipelines {
    pub sprites: wgpu::RenderPipeline,
    pub shapes: wgpu::RenderPipeline,
    /// The size of the picture.
    pub target_layout: wgpu::BindGroupLayout,
    pub image_layout: wgpu::BindGroupLayout,
    pub depth_layout: wgpu::BindGroupLayout,
    pub colors_layout: wgpu::BindGroupLayout,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("skin preview"),
            source: wgpu::ShaderSource::Wgsl(include_str!("preview.wgsl").into()),
        });
        let target_layout = layout_of(
            device,
            wgpu::ShaderStages::VERTEX,
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
        );
        let float = wgpu::TextureSampleType::Float { filterable: false };
        let image_layout = texture_layout(device, float);
        let depth_layout = texture_layout(device, wgpu::TextureSampleType::Uint);
        let colors_layout = texture_layout(device, float);

        let builder = Builder {
            device,
            shader: &shader,
            format,
        };
        let sprites = builder.pipeline(
            ("sprite_vertex", "sprite_fragment"),
            4,
            &[Some(&target_layout), Some(&image_layout)],
        );
        let shapes = builder.pipeline(
            ("shape_vertex", "shape_fragment"),
            2,
            &[
                Some(&target_layout),
                Some(&depth_layout),
                Some(&colors_layout),
            ],
        );
        Self {
            sprites,
            shapes,
            target_layout,
            image_layout,
            depth_layout,
            colors_layout,
        }
    }
}

struct Builder<'a> {
    device: &'a wgpu::Device,
    shader: &'a wgpu::ShaderModule,
    format: wgpu::TextureFormat,
}

impl Builder<'_> {
    /// Each instance gives the vertex shader `vectors` groups of 4 numbers.
    fn pipeline(
        &self,
        (vertex, fragment): (&str, &str),
        vectors: u32,
        layouts: &[Option<&wgpu::BindGroupLayout>],
    ) -> wgpu::RenderPipeline {
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: layouts,
                immediate_size: 0,
            });
        let attributes: Vec<_> = (0..vectors)
            .map(|n| wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: u64::from(n) * 16,
                shader_location: n,
            })
            .collect();
        // Colors are premultiplied, so one with no alpha adds to what is
        // below: this one blend does both normal and additive sprites.
        let target = wgpu::ColorTargetState {
            format: self.format,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        };
        self.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: self.shader,
                    entry_point: Some(vertex),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: (INSTANCE_FLOATS * 4) as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &attributes,
                    })],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: self.shader,
                    entry_point: Some(fragment),
                    targets: &[Some(target)],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
    }
}

fn layout_of(
    device: &wgpu::Device,
    visibility: wgpu::ShaderStages,
    ty: wgpu::BindingType,
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility,
            ty,
            count: None,
        }],
    })
}

fn texture_layout(
    device: &wgpu::Device,
    sample_type: wgpu::TextureSampleType,
) -> wgpu::BindGroupLayout {
    let texture = wgpu::BindingType::Texture {
        sample_type,
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    };
    layout_of(device, wgpu::ShaderStages::FRAGMENT, texture)
}
