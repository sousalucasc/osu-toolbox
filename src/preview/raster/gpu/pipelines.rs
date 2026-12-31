//! The ways the GPU draws: a sprite, a shape colored by its depths, and the
//! capsules a slider body's depths are made of.

use super::batch::INSTANCE_FLOATS;
use super::wgpu;

#[derive(Clone)]
pub struct Pipelines {
    pub sprites: wgpu::RenderPipeline,
    pub shapes: wgpu::RenderPipeline,
    pub capsules: wgpu::RenderPipeline,
    /// Cuts the corners off a finished picture, where GPUI doesn't.
    pub corners: Option<wgpu::RenderPipeline>,
    /// The size of the picture.
    pub target_layout: wgpu::BindGroupLayout,
    pub image_layout: wgpu::BindGroupLayout,
    pub depth_layout: wgpu::BindGroupLayout,
    pub colors_layout: wgpu::BindGroupLayout,
}

impl Pipelines {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, cuts_corners: bool) -> Self {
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
        let depth_layout = texture_layout(device, float);
        let colors_layout = texture_layout(device, float);

        let builder = Builder {
            device,
            shader: &shader,
        };
        let sprites = builder.pipeline(
            ("sprite_vertex", "sprite_fragment"),
            4,
            &[Some(&target_layout), Some(&image_layout)],
            blended(format),
        );
        let shapes = builder.pipeline(
            ("shape_vertex", "shape_fragment"),
            2,
            &[
                Some(&target_layout),
                Some(&depth_layout),
                Some(&colors_layout),
            ],
            blended(format),
        );
        let capsules = builder.pipeline(("capsule_vertex", "capsule_fragment"), 2, &[], deepest());
        let corners = cuts_corners.then(|| {
            builder.pipeline(
                ("corner_vertex", "corner_fragment"),
                0,
                &[Some(&target_layout)],
                kept_by_alpha(format),
            )
        });
        Self {
            sprites,
            shapes,
            capsules,
            corners,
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
}

/// Colors are premultiplied, so one with no alpha adds to what is below:
/// this one blend does both normal and additive sprites.
fn blended(format: wgpu::TextureFormat) -> wgpu::ColorTargetState {
    wgpu::ColorTargetState {
        format,
        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    }
}

/// Multiplies the picture by the alpha drawn over it.
fn kept_by_alpha(format: wgpu::TextureFormat) -> wgpu::ColorTargetState {
    let by_alpha = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::SrcAlpha,
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::ColorTargetState {
        format,
        blend: Some(wgpu::BlendState {
            color: by_alpha,
            alpha: by_alpha,
        }),
        write_mask: wgpu::ColorWrites::ALL,
    }
}

/// A slider body's depths, where the deepest of overlapping capsules wins,
/// as in lazer's `Path.DrawNode.cs`.
fn deepest() -> wgpu::ColorTargetState {
    let max = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Max,
    };
    wgpu::ColorTargetState {
        format: wgpu::TextureFormat::R8Unorm,
        blend: Some(wgpu::BlendState {
            color: max,
            alpha: max,
        }),
        write_mask: wgpu::ColorWrites::ALL,
    }
}

impl Builder<'_> {
    /// Each instance gives the vertex shader `vectors` groups of 4 numbers.
    fn pipeline(
        &self,
        (vertex, fragment): (&str, &str),
        vectors: u32,
        layouts: &[Option<&wgpu::BindGroupLayout>],
        target: wgpu::ColorTargetState,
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
