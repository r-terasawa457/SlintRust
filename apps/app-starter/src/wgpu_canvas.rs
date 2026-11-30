//! Optional WGPU 30 custom WGSL shader texture embedding for Slint 1.19.
//!
//! Enabled via `--features wgpu-embed` (`slint/renderer-femtovg-wgpu` + `slint/unstable-wgpu-30`).
//! Shares Slint's own `wgpu::Device` and `wgpu::Queue` via `Window::set_rendering_notifier`
//! and embeds the rendered `wgpu::Texture` zero-copy into a Slint `Image` element.

use std::time::Instant;

use slint::wgpu_30::wgpu;
use slint::{ComponentHandle, GraphicsAPI, Image, RenderingState};

use crate::StarterWindow;

const TEX_WIDTH: u32 = 384;
const TEX_HEIGHT: u32 = 180;

const SHADER_WGSL: &str = r#"
struct Uniforms {
    time: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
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
    out.uv = p * 0.5 + vec2<f32>(0.5, 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let t = u.time;

    // Animated dual-wave spectrum + subtle radial glow
    let wave1 = 0.5 + 0.22 * sin(uv.x * 14.0 - t * 3.2) * cos(uv.x * 3.0 + t * 0.8);
    let wave2 = 0.5 + 0.18 * cos(uv.x * 22.0 + t * 2.4);
    let d1 = abs(uv.y - wave1);
    let d2 = abs(uv.y - wave2);

    let line1 = smoothstep(0.032, 0.004, d1);
    let line2 = smoothstep(0.028, 0.004, d2);
    let glow = exp(-d1 * 10.0) * 0.35 + exp(-d2 * 12.0) * 0.25;

    // Subtle grid background
    let gx = step(0.985, fract(uv.x * 8.0));
    let gy = step(0.975, fract(uv.y * 4.0));
    let grid = max(gx, gy) * 0.08;

    let bg = vec3<f32>(0.07, 0.10, 0.15) + vec3<f32>(grid);
    let col1 = vec3<f32>(0.23, 0.51, 0.96); // blue
    let col2 = vec3<f32>(0.06, 0.73, 0.51); // emerald

    let rgb = bg + col1 * (line1 + glow * 0.6) + col2 * (line2 + glow * 0.4);
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

struct GpuState {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    uniform_buf: wgpu::Buffer,
    texture: wgpu::Texture,
    texture_view: wgpu::TextureView,
    started_at: Instant,
}

/// Select the WGPU 30 backend before creating any Slint window.
pub fn select_wgpu_backend() -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new()
        .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::default())
        .select()
}

/// Attach a `RenderingNotifier` that renders the WGSL shader into a shared `wgpu::Texture`
/// and binds it to `StarterWindow::wgpu_texture`.
pub fn attach_wgpu_shader(ui: &StarterWindow) -> Result<(), slint::SetRenderingNotifierError> {
    let ui_weak = ui.as_weak();
    let mut gpu_state: Option<GpuState> = None;

    ui.set_wgpu_enabled(true);
    ui.set_wgpu_status_text(
        "WGPU 30 active: 384x180 WGSL fragment shader embedded via slint::Image::try_from(wgpu::Texture)".into(),
    );

    ui.window().set_rendering_notifier(move |state, graphics_api| {
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };

        match (state, graphics_api) {
            (RenderingState::RenderingSetup, GraphicsAPI::WGPU30 { device, .. }) => {
                let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("app-starter-wave-wgsl"),
                    source: wgpu::ShaderSource::Wgsl(SHADER_WGSL.into()),
                });

                let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("app-starter-uniforms"),
                    size: 16,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });

                let bind_group_layout =
                    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                        label: Some("app-starter-bgl"),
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
                    label: Some("app-starter-bg"),
                    layout: &bind_group_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buf.as_entire_binding(),
                    }],
                });

                let pipeline_layout =
                    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("app-starter-pl"),
                        bind_group_layouts: &[Some(&bind_group_layout)],
                        immediate_size: 0,
                    });

                let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("app-starter-pipeline"),
                    layout: Some(&pipeline_layout),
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
                    label: Some("app-starter-gpu-tex"),
                    size: wgpu::Extent3d {
                        width: TEX_WIDTH,
                        height: TEX_HEIGHT,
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
                    ui.set_wgpu_texture(imported);
                }

                gpu_state = Some(GpuState {
                    pipeline,
                    bind_group,
                    uniform_buf,
                    texture,
                    texture_view,
                    started_at: Instant::now(),
                });
            }
            (RenderingState::BeforeRendering, GraphicsAPI::WGPU30 { device, queue, .. }) => {
                if let Some(gpu) = gpu_state.as_ref() {
                    let t = gpu.started_at.elapsed().as_secs_f32();
                    let bytes: [u8; 16] = [
                        t.to_le_bytes()[0],
                        t.to_le_bytes()[1],
                        t.to_le_bytes()[2],
                        t.to_le_bytes()[3],
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ];
                    queue.write_buffer(&gpu.uniform_buf, 0, &bytes);

                    let mut encoder =
                        device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("app-starter-encoder"),
                        });
                    {
                        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("app-starter-pass"),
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
                        ui.set_wgpu_texture(imported);
                    }
                }
            }
            (RenderingState::RenderingTeardown, _) => {
                gpu_state = None;
            }
            _ => {}
        }
    })
}
