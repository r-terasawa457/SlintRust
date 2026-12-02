//! Optional WGPU 30 real-time GPU color-grading & transition WGSL preview shader.
//!
//! Enabled via `--features wgpu-preview` (`slint/renderer-femtovg-wgpu` + `slint/unstable-wgpu-30`).
//! Shares Slint's own `wgpu::Device` & `wgpu::Queue` via `Window::set_rendering_notifier`
//! and binds the rendered `wgpu::Texture` zero-copy into `VideoStudioWindow::preview_image`.

use std::sync::{Arc, Mutex};

use slint::wgpu_30::wgpu;
use slint::{ComponentHandle, GraphicsAPI, Image, RenderingState};

use crate::VideoStudioWindow;

const GPU_WIDTH: u32 = 640;
const GPU_HEIGHT: u32 = 360;

#[derive(Debug, Clone, Copy)]
pub struct GpuPreviewParams {
    pub time_sec: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub vignette: f32,
    pub transition_progress: f32,
    pub scene_index: f32,
}

impl Default for GpuPreviewParams {
    fn default() -> Self {
        Self {
            time_sec: 0.0,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 0.0,
            vignette: 0.0,
            transition_progress: 1.0,
            scene_index: 0.0,
        }
    }
}

const NLE_GRADE_WGSL: &str = r#"
struct Uniforms {
    time_sec: f32,
    brightness: f32,
    contrast: f32,
    saturation: f32,
    temperature: f32,
    vignette: f32,
    transition_progress: f32,
    scene_index: f32,
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    var out: VsOut;
    let p = positions[idx];
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let t = u.time_sec;

    // Procedural multi-scene generator on GPU
    var col = vec3<f32>(0.07, 0.11, 0.22);
    if (u.scene_index < 0.5) {
        let gx = abs(fract(uv.x * 12.0 + t * 0.6) - 0.5);
        let gy = abs(fract(uv.y * 8.0 + t * 1.1) - 0.5);
        let grid = select(0.0, 1.0, gx > 0.46 || gy > 0.45);
        let pulse = 0.5 + 0.5 * sin(t * 2.0 + uv.x * 6.0);
        col = vec3<f32>(0.07 + 0.15 * uv.x + 0.35 * grid * pulse,
                        0.11 + 0.24 * (1.0 - uv.y) + 0.60 * grid,
                        0.26 + 0.45 * (1.0 - uv.y * 0.6) + 0.72 * grid);
    } else if (u.scene_index < 1.5) {
        let sun = exp(-dot(uv - vec2<f32>(0.5 + 0.14 * sin(t * 0.7), 0.36), uv - vec2<f32>(0.5 + 0.14 * sin(t * 0.7), 0.36)) * 28.0);
        col = vec3<f32>(0.76 * (1.0 - uv.y) + 0.35 * sun,
                        0.30 * (1.0 - uv.y) + 0.20 * uv.x + 0.45 * sun,
                        0.36 * uv.y + 0.18 * (1.0 - uv.x));
    } else {
        let ribbon = sin(uv.x * 9.0 - t * 2.2 + sin(uv.y * 4.0));
        let band = exp(-pow(uv.y - (0.42 + 0.16 * ribbon), 2.0) * 32.0);
        col = vec3<f32>(0.05 + 0.19 * band, 0.09 + 0.82 * band, 0.16 + 0.64 * band);
    }

    // Real-time GPU Color Grading
    col = (col + vec3<f32>(u.brightness) - vec3<f32>(0.5)) * u.contrast + vec3<f32>(0.5);
    let luma = dot(col, vec3<f32>(0.299, 0.587, 0.114));
    col = mix(vec3<f32>(luma), col, u.saturation);
    col.r = col.r + u.temperature * 0.12;
    col.b = col.b - u.temperature * 0.12;

    let d = uv - vec2<f32>(0.5, 0.5);
    let vig = clamp(1.0 - dot(d, d) * 4.0 * u.vignette, 0.15, 1.0);
    col = col * vig * clamp(u.transition_progress, 0.0, 1.0);

    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

struct GpuPreviewState {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform_buf: wgpu::Buffer,
    texture: wgpu::Texture,
    texture_view: wgpu::TextureView,
}

pub fn select_wgpu_backend() -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new()
        .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::default())
        .select()
}

pub fn attach_wgpu_preview(
    ui: &VideoStudioWindow,
    shared_params: Arc<Mutex<GpuPreviewParams>>,
) -> Result<(), slint::SetRenderingNotifierError> {
    let ui_weak = ui.as_weak();
    let mut gpu_state: Option<GpuPreviewState> = None;

    let res = ui.window().set_rendering_notifier(move |state, graphics_api| {
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        match (state, graphics_api) {
            (RenderingState::RenderingSetup, GraphicsAPI::WGPU30 { device, .. }) => {
                let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("video-studio-grade-wgsl"),
                    source: wgpu::ShaderSource::Wgsl(NLE_GRADE_WGSL.into()),
                });
                let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("video-studio-uniforms"),
                    size: 32,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("video-studio-bgl"),
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    }],
                });
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("video-studio-bg"),
                    layout: &bgl,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buf.as_entire_binding(),
                    }],
                });
                let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("video-studio-pl"),
                    bind_group_layouts: &[Some(&bgl)],
                    immediate_size: 0,
                });
                let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("video-studio-pipeline"),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        buffers: &[],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_main"),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            blend: Some(wgpu::BlendState::REPLACE),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                });
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("video-studio-gpu-tex"),
                    size: wgpu::Extent3d {
                        width: GPU_WIDTH,
                        height: GPU_HEIGHT,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                if let Ok(imported) = Image::try_from(texture.clone()) {
                    ui.set_preview_image(imported);
                }
                gpu_state = Some(GpuPreviewState {
                    pipeline,
                    bind_group,
                    uniform_buf,
                    texture,
                    texture_view,
                });
            }
            (RenderingState::BeforeRendering, GraphicsAPI::WGPU30 { device, queue, .. }) => {
                if let Some(gpu) = gpu_state.as_ref() {
                    let p = *shared_params.lock().unwrap();
                    let floats = [
                        p.time_sec,
                        p.brightness,
                        p.contrast,
                        p.saturation,
                        p.temperature,
                        p.vignette,
                        p.transition_progress,
                        p.scene_index,
                    ];
                    let mut bytes = [0u8; 32];
                    for (i, f) in floats.iter().enumerate() {
                        bytes[i * 4..(i + 1) * 4].copy_from_slice(&f.to_le_bytes());
                    }
                    queue.write_buffer(&gpu.uniform_buf, 0, &bytes);

                    let mut encoder =
                        device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("video-studio-encoder"),
                        });
                    {
                        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("video-studio-pass"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &gpu.texture_view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            occlusion_query_set: None,
                            timestamp_writes: None,
                            multiview_mask: None,
                        });
                        pass.set_pipeline(&gpu.pipeline);
                        pass.set_bind_group(0, &gpu.bind_group, &[]);
                        pass.draw(0..3, 0..1);
                    }
                    queue.submit(Some(encoder.finish()));

                    if let Ok(imported) = Image::try_from(gpu.texture.clone()) {
                        ui.set_preview_image(imported);
                    }
                }
            }
            (RenderingState::RenderingTeardown, _) => {
                gpu_state = None;
            }
            _ => {}
        }
    });
    if res.is_ok() {
        ui.set_wgpu_active(true);
    }
    res
}
