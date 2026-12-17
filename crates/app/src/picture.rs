//! The mirror's picture: one GPU texture that each new frame overwrites in
//! place, drawn with a small shader.
//!
//! An `image::Handle` per frame cannot show a live picture. iced uploads an
//! image over 2 MiB (a 1080p frame is 8 MiB) on a worker thread and draws
//! nothing for it until the upload is done, so every new frame left the
//! panel empty for a moment: the mirror flashed on the real-card PC, or showed nothing
//! at all. It also keeps each upload for 60 more frames (its eviction grace),
//! about 1 GB of video memory at 30 fps. Here the previous frame stays in the
//! texture until the next one is written over it, in the same submission as
//! the draw that shows it.

use std::fmt;
use std::sync::Arc;

use iced::widget::shader::{self, Viewport};
use iced::{Rectangle, mouse, wgpu};

/// A picture to draw: `pixels` (RGBA, `width`×`height`) and its
/// `generation`. A new generation is uploaded; the same one is drawn again
/// from the texture. `crop` is the part shown, as `[u0, v0, u1, v1]` in 0..1
/// of the picture.
#[derive(Clone)]
pub struct Picture {
    pub pixels: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub generation: u64,
    pub crop: [f32; 4],
}

impl<M> shader::Program<M> for Picture {
    type State = ();
    type Primitive = Primitive;

    fn draw(&self, _: &(), _: mouse::Cursor, _: Rectangle) -> Primitive {
        Primitive(self.clone())
    }
}

pub struct Primitive(Picture);

impl fmt::Debug for Primitive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture")
            .field("width", &self.0.width)
            .field("height", &self.0.height)
            .field("generation", &self.0.generation)
            .field("crop", &self.0.crop)
            .finish()
    }
}

impl shader::Primitive for Primitive {
    type Pipeline = Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _bounds: &Rectangle,
        _viewport: &Viewport,
    ) {
        pipeline.upload(device, queue, &self.0);
    }

    fn draw(&self, pipeline: &Pipeline, pass: &mut wgpu::RenderPass<'_>) -> bool {
        // The pass's viewport is the widget's bounds: the quad fills them.
        if let Some(t) = &pipeline.texture {
            pass.set_pipeline(&pipeline.pipeline);
            pass.set_bind_group(0, &t.bind_group, &[]);
            pass.draw(0..4, 0..1);
        }
        true
    }
}

/// The texture of the picture on screen, its size and what it holds.
struct Texture {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    size: (u32, u32),
    generation: u64,
    crop: [f32; 4],
}

/// One per renderer. The mirror draws a single picture, so there is one
/// texture; a second picture in the same frame would draw the last one
/// prepared.
pub struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    format: wgpu::TextureFormat,
    texture: Option<Texture>,
}

const SHADER: &str = r"
struct Crop { uv: vec4<f32> };
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;
@group(0) @binding(2) var<uniform> crop: Crop;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// A quad over the whole viewport, as a strip of four vertices.
@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    let x = f32(i & 1u);
    let y = f32(i >> 1u);
    var out: Out;
    out.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(mix(crop.uv.x, crop.uv.z, x), mix(crop.uv.y, crop.uv.w, y));
    return out;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(picture, picture_sampler, in.uv).rgb, 1.0);
}
";

impl shader::Pipeline for Pipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("iwr picture"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("iwr picture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("iwr picture"),
            bind_group_layouts: &[&layout],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("iwr picture"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("iwr picture"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("iwr picture crop"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            sampler,
            uniforms,
            format,
            texture: None,
        }
    }
}

impl Pipeline {
    /// Writes `p` into the texture unless it holds it already (same
    /// generation and crop); a new size gets a new texture.
    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, p: &Picture) {
        let size = (p.width, p.height);
        let expected = (p.width as usize) * (p.height as usize) * 4;
        if p.width == 0 || p.height == 0 || p.pixels.len() < expected {
            return;
        }
        if self.texture.as_ref().is_none_or(|t| t.size != size) {
            // Sampled as stored: an sRGB view of an sRGB target, a plain one
            // otherwise, so the colours arrive unchanged.
            let format = if self.format.is_srgb() {
                wgpu::TextureFormat::Rgba8UnormSrgb
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("iwr picture"),
                size: wgpu::Extent3d {
                    width: p.width,
                    height: p.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("iwr picture"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.uniforms.as_entire_binding(),
                    },
                ],
            });
            self.texture = Some(Texture {
                texture,
                bind_group,
                size,
                generation: u64::MAX,
                crop: [f32::NAN; 4],
            });
        }
        let Some(t) = self.texture.as_mut() else {
            return;
        };
        if t.generation != p.generation {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &t.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &p.pixels[..expected],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(p.width * 4),
                    rows_per_image: Some(p.height),
                },
                wgpu::Extent3d {
                    width: p.width,
                    height: p.height,
                    depth_or_array_layers: 1,
                },
            );
            t.generation = p.generation;
        }
        if t.crop != p.crop {
            let bytes: Vec<u8> = p.crop.iter().flat_map(|v| v.to_le_bytes()).collect();
            queue.write_buffer(&self.uniforms, 0, &bytes);
            t.crop = p.crop;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SHADER;
    use iced::wgpu::naga;

    /// The shader parses and validates, as wgpu checks it at the first
    /// draw (a reserved word once stopped the overlay drawing at all).
    #[test]
    fn the_shader_is_valid_wgsl() {
        let module = naga::front::wgsl::parse_str(SHADER).expect("WGSL parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(&module)
        .expect("WGSL validates");
    }
}
