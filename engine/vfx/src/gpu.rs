//! GPU half of the VFX system: particle compute pipelines + buffers, decal
//! accumulation texture, light and shockwave instance passes.
//!
//! This module never reads anything back from the GPU. The CPU uploads
//! per-frame uniforms plus compact spawn requests / stamps / instances, the
//! compute shaders do spawn/update/compact in storage buffers, and the draw is
//! an indirect draw sized by a counter that only the GPU ever reads.
//!
//! Bind groups used here live at `@group(2)` (frame data) and `@group(3)`
//! (pass resources), leaving the renderer's own `@group(0)`/`(1)` untouched.

use bytemuck::{Pod, Zeroable};
use glam::Vec2;
use wgpu::util::DeviceExt;

use crate::effects::{EmitterGpu, MAX_EMITTERS};
use crate::quality::{MAX_DECALS, MAX_LIGHTS, MAX_SHOCKWAVES};
use crate::vfx::{DecalStamp, LightInst, ShockInst, SpawnRequest, Vfx};

pub const DECAL_W: u32 = 2048;
pub const DECAL_H: u32 = 1152;
pub const MAX_RECTS: usize = 64;
/// Capacity of the spawn-request buffer (requests per frame).
pub const MAX_REQUESTS: usize = 4096 + 64;
pub const DIST_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
const DECAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const PARTICLE_BYTES: u64 = 40;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameU {
    view: [f32; 4],
    screen: [f32; 4],
    t: [f32; 4],
    ints: [u32; 4],
    caps: [u32; 4],
    map: [f32; 4],
    owners: [[f32; 4]; crate::vfx::OWNER_SLOTS],
    rects: [[f32; 4]; MAX_RECTS],
    turns: [[f32; 4]; MAX_RECTS],
}

/// Values the renderer hands to the VFX passes each frame.
#[derive(Clone, Copy, Debug)]
pub struct FrameParams {
    /// World -> clip: scale xy, offset zw (already shaken / zoomed).
    pub view: [f32; 4],
    pub width: f32,
    pub height: f32,
    pub ppm: f32,
    pub time: f32,
    /// Seconds simulated by the particle compute this frame.
    pub dt: f32,
    /// Screen density factor (the renderer's `Renderer::density`, possibly scaled).
    pub density: f32,
}

/// Per-frame GPU-side statistics (CPU-known counts only; no readback).
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuFrameStats {
    pub dispatches: u32,
    pub spawn_requests: u32,
    pub spawn_particles: u32,
    pub decal_stamps: u32,
    pub lights: u32,
    pub shocks: u32,
    pub uploaded_bytes: u64,
}

/// The particle pool. The big storage buffers are kept alive by the bind
/// groups, so only the indirect-args buffer needs a handle of its own.
struct SimBuffers {
    #[cfg(feature = "debug-readback")]
    counters: wgpu::Buffer,
    args: wgpu::Buffer,
    sim_group: wgpu::BindGroup,
    fin_group: wgpu::BindGroup,
    draw_group: wgpu::BindGroup,
    capacity: u32,
}

pub struct VfxGpu {
    hdr_format: wgpu::TextureFormat,
    // layouts
    bgl_sim: wgpu::BindGroupLayout,
    bgl_fin: wgpu::BindGroupLayout,
    bgl_draw: wgpu::BindGroupLayout,
    // pipelines
    p_init: wgpu::ComputePipeline,
    p_update: wgpu::ComputePipeline,
    p_emit: wgpu::ComputePipeline,
    p_final: wgpu::ComputePipeline,
    p_particles: wgpu::RenderPipeline,
    p_stamp: wgpu::RenderPipeline,
    p_decal: wgpu::RenderPipeline,
    p_light: wgpu::RenderPipeline,
    p_shock: wgpu::RenderPipeline,
    // frame data
    frame_buf: wgpu::Buffer,
    emitter_buf: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    frame_template: FrameU,
    // pool
    sim: SimBuffers,
    requests: wgpu::Buffer,
    // decals / lights / shocks
    decal_tex: wgpu::Texture,
    decal_view: wgpu::TextureView,
    decal_group: wgpu::BindGroup,
    stamp_buf: wgpu::Buffer,
    light_buf: wgpu::Buffer,
    shock_buf: wgpu::Buffer,
    dist_view: wgpu::TextureView,
    dist_size: (u32, u32),
    dist_dirty: bool,
    // state
    parity: u32,
    frame_index: u32,
    init_pending: bool,
    n_lights: u32,
    n_shocks: u32,
    pub stats: GpuFrameStats,
}

fn rw_entry(binding: u32, read_only: bool, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn e(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource: b.as_entire_binding() }
}

fn premul_over() -> wgpu::BlendState {
    wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING
}

fn additive() -> wgpu::BlendState {
    let c = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::BlendState { color: c, alpha: c }
}

/// dst' = dst * (1 + src): lights illuminate what is already drawn.
fn light_blend() -> wgpu::BlendState {
    wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Dst,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
    }
}

fn instance_layout(stride: u64, attrs: &[wgpu::VertexAttribute]) -> wgpu::VertexBufferLayout<'_> {
    wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Instance, attributes: attrs }
}

#[allow(clippy::too_many_arguments)]
fn render_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    vs: &str,
    fs: &str,
    buffers: &[wgpu::VertexBufferLayout],
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
) -> wgpu::RenderPipeline {
    let bufs: Vec<Option<wgpu::VertexBufferLayout>> = buffers.iter().cloned().map(Some).collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState { module, entry_point: Some(vs), compilation_options: Default::default(), buffers: &bufs },
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: Some(blend), write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Shader sources, exposed for validation tests.
pub mod src {
    pub const COMMON: &str = include_str!("shaders/vfx_common.wgsl");
    pub const SIM: &str = include_str!("shaders/particles_sim.wgsl");
    pub const DRAW: &str = include_str!("shaders/particles_draw.wgsl");
    pub const DECAL: &str = include_str!("shaders/decal.wgsl");
    pub const LIGHT: &str = include_str!("shaders/light.wgsl");
    pub const SHOCK: &str = include_str!("shaders/shock.wgsl");
}

fn module(device: &wgpu::Device, label: &str, body: &str) -> wgpu::ShaderModule {
    let full = format!("{}{}", src::COMMON, body);
    device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(full.into()) })
}

impl VfxGpu {
    /// `hdr_format` is the renderer's scene target; `width`/`height` the output size.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        hdr_format: wgpu::TextureFormat,
        arena: Vec2,
        rects: &[[[f32; 4]; 2]],
        width: u32,
        height: u32,
        capacity: u32,
        emitters: &[EmitterGpu],
    ) -> Self {
        let all = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE;
        let bgl_frame = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vfx frame"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: all,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: all,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let c = wgpu::ShaderStages::COMPUTE;
        let bgl_sim = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vfx sim"),
            entries: &[rw_entry(0, false, c), rw_entry(1, false, c), rw_entry(2, false, c), rw_entry(3, false, c), rw_entry(4, true, c)],
        });
        let bgl_fin = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vfx finalize"),
            entries: &[rw_entry(3, false, c), rw_entry(5, false, c)],
        });
        let v = wgpu::ShaderStages::VERTEX;
        let bgl_draw = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vfx draw"),
            entries: &[rw_entry(0, true, v), rw_entry(1, true, v)],
        });
        let bgl_decal = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vfx decal"),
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
            ],
        });

        let layout = |label: &str, g3: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[None, None, Some(&bgl_frame), Some(g3)],
                immediate_size: 0,
            })
        };
        let layout_nog3 = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vfx frame only"),
            bind_group_layouts: &[None, None, Some(&bgl_frame)],
            immediate_size: 0,
        });
        let lay_sim = layout("vfx sim", &bgl_sim);
        let lay_fin = layout("vfx fin", &bgl_fin);
        let lay_draw = layout("vfx draw", &bgl_draw);
        let lay_decal = layout("vfx decal", &bgl_decal);

        let m_sim = module(device, "vfx sim", src::SIM);
        let m_draw = module(device, "vfx particles", src::DRAW);
        let m_decal = module(device, "vfx decal", src::DECAL);
        let m_light = module(device, "vfx light", src::LIGHT);
        let m_shock = module(device, "vfx shock", src::SHOCK);

        let compute = |label: &str, lay: &wgpu::PipelineLayout, entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(lay),
                module: &m_sim,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let p_init = compute("vfx init", &lay_sim, "init_free");
        let p_update = compute("vfx update", &lay_sim, "update");
        let p_emit = compute("vfx emit", &lay_sim, "emit");
        let p_final = compute("vfx finalize", &lay_fin, "finalize");

        let p_particles =
            render_pipeline(device, "vfx particles", &lay_draw, &m_draw, "vs_particle", "fs_particle", &[], hdr_format, premul_over());
        let stamp_attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];
        let p_stamp = render_pipeline(
            device,
            "vfx stamp",
            &layout_nog3,
            &m_decal,
            "vs_stamp",
            "fs_stamp",
            &[instance_layout(48, &stamp_attrs)],
            DECAL_FORMAT,
            premul_over(),
        );
        let p_decal =
            render_pipeline(device, "vfx decal", &lay_decal, &m_decal, "vs_decal_comp", "fs_decal_comp", &[], hdr_format, premul_over());
        let inst2 = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
        let p_light = render_pipeline(
            device,
            "vfx light",
            &layout_nog3,
            &m_light,
            "vs_light",
            "fs_light",
            &[instance_layout(32, &inst2)],
            hdr_format,
            light_blend(),
        );
        let p_shock = render_pipeline(
            device,
            "vfx shock",
            &layout_nog3,
            &m_shock,
            "vs_shock",
            "fs_shock",
            &[instance_layout(32, &inst2)],
            DIST_FORMAT,
            additive(),
        );

        // Frame uniform + emitter table.
        let mut frame_template = FrameU::zeroed();
        frame_template.map = [arena.x, arena.y, rects.len().min(MAX_RECTS) as f32, 0.0];
        for (i, r) in rects.iter().take(MAX_RECTS).enumerate() {
            frame_template.rects[i] = r[0];
            frame_template.turns[i] = r[1];
        }
        let frame_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx frame"),
            size: std::mem::size_of::<FrameU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut table = vec![EmitterGpu::zeroed(); MAX_EMITTERS];
        for (i, e) in emitters.iter().take(MAX_EMITTERS).enumerate() {
            table[i] = *e;
        }
        let emitter_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vfx emitters"),
            contents: bytemuck::cast_slice(&table),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx frame"),
            layout: &bgl_frame,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: frame_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: emitter_buf.as_entire_binding() },
            ],
        });

        let requests = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx requests"),
            size: (MAX_REQUESTS * std::mem::size_of::<SpawnRequest>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sim = Self::make_sim(device, queue, &bgl_sim, &bgl_fin, &bgl_draw, &requests, capacity);

        // Decal accumulation texture.
        let decal_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vfx decals"),
            size: wgpu::Extent3d { width: DECAL_W, height: DECAL_H, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DECAL_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let decal_view = decal_tex.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vfx decal sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let decal_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx decal"),
            layout: &bgl_decal,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&decal_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        let mk = |label: &str, size: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let stamp_buf = mk("vfx stamps", (MAX_DECALS * 48) as u64);
        let light_buf = mk("vfx lights", (MAX_LIGHTS * 32) as u64);
        let shock_buf = mk("vfx shocks", (MAX_SHOCKWAVES * 32) as u64);
        let (dist_view, dist_size) = Self::make_dist(device, width, height);

        Self {
            hdr_format,
            bgl_sim,
            bgl_fin,
            bgl_draw,
            p_init,
            p_update,
            p_emit,
            p_final,
            p_particles,
            p_stamp,
            p_decal,
            p_light,
            p_shock,
            frame_buf,
            emitter_buf,
            frame_group,
            frame_template,
            sim,
            requests,
            decal_tex,
            decal_view,
            decal_group,
            stamp_buf,
            light_buf,
            shock_buf,
            dist_view,
            dist_size,
            dist_dirty: true,
            parity: 0,
            frame_index: 0,
            init_pending: true,
            n_lights: 0,
            n_shocks: 0,
            stats: GpuFrameStats::default(),
        }
    }

    fn make_sim(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bgl_sim: &wgpu::BindGroupLayout,
        bgl_fin: &wgpu::BindGroupLayout,
        bgl_draw: &wgpu::BindGroupLayout,
        requests: &wgpu::Buffer,
        capacity: u32,
    ) -> SimBuffers {
        let cap = capacity.max(64) as u64;
        let buf = |label: &str, size: u64, usage: wgpu::BufferUsages| {
            device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false })
        };
        let st = wgpu::BufferUsages::STORAGE;
        let particles = buf("vfx particles", cap * PARTICLE_BYTES, st);
        let alive = buf("vfx alive", cap * 8, st);
        let free_list = buf("vfx free", cap * 4, st);
        let counters = buf("vfx counters", 16, st | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC);
        let args = buf("vfx args", 32, st | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST);
        // draw(6 verts, 0 instances) + dispatch(0, 1, 1)
        queue.write_buffer(&args, 0, bytemuck::cast_slice(&[6u32, 0, 0, 0, 0, 1, 1, 0]));
        let sim_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx sim"),
            layout: bgl_sim,
            entries: &[e(0, &particles), e(1, &alive), e(2, &free_list), e(3, &counters), e(4, requests)],
        });
        let fin_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx fin"),
            layout: bgl_fin,
            entries: &[e(3, &counters), e(5, &args)],
        });
        let draw_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx draw"),
            layout: bgl_draw,
            entries: &[e(0, &particles), e(1, &alive)],
        });
        SimBuffers {
            #[cfg(feature = "debug-readback")]
            counters: counters.clone(),
            args,
            sim_group,
            fin_group,
            draw_group,
            capacity: cap as u32,
        }
    }

    fn make_dist(device: &wgpu::Device, width: u32, height: u32) -> (wgpu::TextureView, (u32, u32)) {
        let (w, h) = ((width / 2).max(1), (height / 2).max(1));
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vfx distortion"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DIST_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        (tex.create_view(&Default::default()), (w, h))
    }

    pub fn capacity(&self) -> u32 {
        self.sim.capacity
    }

    pub fn hdr_format(&self) -> wgpu::TextureFormat {
        self.hdr_format
    }

    /// Half-resolution distortion target (UV offsets), sampled by the composite pass.
    pub fn distortion_view(&self) -> &wgpu::TextureView {
        &self.dist_view
    }

    /// Recreate the distortion target for a new output size. The caller must
    /// rebuild any bind group that referenced `distortion_view()`.
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let (v, s) = Self::make_dist(device, width, height);
        self.dist_view = v;
        self.dist_size = s;
        self.dist_dirty = true;
    }

    /// Reallocate the particle pool (quality preset change). Live particles are lost.
    pub fn set_capacity(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, capacity: u32) {
        if capacity.max(64) == self.sim.capacity {
            return;
        }
        self.sim = Self::make_sim(device, queue, &self.bgl_sim, &self.bgl_fin, &self.bgl_draw, &self.requests, capacity);
        self.parity = 0;
        self.init_pending = true;
    }

    /// Update the arena mapping / map blocks (decal mask): each is a rect (min, max) and
    /// its turn about the centre (cos, sin).
    pub fn set_map(&mut self, arena: Vec2, rects: &[[[f32; 4]; 2]]) {
        self.frame_template.map = [arena.x, arena.y, rects.len().min(MAX_RECTS) as f32, 0.0];
        self.frame_template.rects = [[0.0; 4]; MAX_RECTS];
        for (i, r) in rects.iter().take(MAX_RECTS).enumerate() {
            self.frame_template.rects[i] = r[0];
            self.frame_template.turns[i] = r[1];
        }
    }

    /// Upload the frame's data and record the compute pass and decal stamping.
    /// Consumes (and clears) the CPU-side requests and stamps in `vfx`.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        vfx: &mut Vfx,
        fp: &FrameParams,
    ) {
        if vfx.take_capacity_dirty() {
            self.set_capacity(device, queue, vfx.params.particle_capacity);
        }
        let mut stats = GpuFrameStats::default();
        let reqs = vfx.requests();
        let n_req = reqs.len().min(MAX_REQUESTS);
        let total: u32 = reqs[..n_req].last().map_or(0, |r| r.first + r.count);

        // Frame uniform.
        self.frame_index = self.frame_index.wrapping_add(1);
        let mut u = self.frame_template;
        u.view = fp.view;
        u.screen = [fp.width, fp.height, 1.0 / fp.width, 1.0 / fp.height];
        u.t = [fp.time, fp.ppm, fp.density, fp.dt.clamp(0.0, 0.05)];
        u.ints = [self.frame_index.wrapping_mul(0x9E37_79B1), self.parity, total, n_req as u32];
        u.caps = [self.sim.capacity, 0, 0, 0];
        for (i, c) in vfx.owner_colors().iter().enumerate() {
            u.owners[i] = [c[0], c[1], c[2], 1.0];
        }
        queue.write_buffer(&self.frame_buf, 0, bytemuck::bytes_of(&u));
        stats.uploaded_bytes += std::mem::size_of::<FrameU>() as u64;
        if n_req > 0 {
            queue.write_buffer(&self.requests, 0, bytemuck::cast_slice(&reqs[..n_req]));
            stats.uploaded_bytes += (n_req * std::mem::size_of::<SpawnRequest>()) as u64;
        }

        // Compute: init (once) -> update -> emit -> finalize.
        {
            let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("vfx particles"), timestamp_writes: None });
            cp.set_bind_group(2, &self.frame_group, &[]);
            cp.set_bind_group(3, &self.sim.sim_group, &[]);
            if self.init_pending {
                cp.set_pipeline(&self.p_init);
                cp.dispatch_workgroups(self.sim.capacity.div_ceil(64), 1, 1);
                self.init_pending = false;
                stats.dispatches += 1;
            }
            cp.set_pipeline(&self.p_update);
            cp.dispatch_workgroups_indirect(&self.sim.args, 16);
            stats.dispatches += 1;
            if total > 0 {
                cp.set_pipeline(&self.p_emit);
                cp.dispatch_workgroups(total.div_ceil(64), 1, 1);
                stats.dispatches += 1;
            }
            cp.set_pipeline(&self.p_final);
            cp.set_bind_group(3, &self.sim.fin_group, &[]);
            cp.dispatch_workgroups(1, 1, 1);
            stats.dispatches += 1;
        }
        // The list written this frame is next frame's input.
        self.parity ^= 1;
        stats.spawn_requests = n_req as u32;
        stats.spawn_particles = total;

        // Decals: clear on a new round, stamp new marks (instanced, only when any).
        let clear = vfx.take_clear_decals();
        let stamps = vfx.decal_stamps();
        let n_st = stamps.len().min(MAX_DECALS);
        if n_st > 0 {
            queue.write_buffer(&self.stamp_buf, 0, bytemuck::cast_slice(&stamps[..n_st]));
            stats.uploaded_bytes += (n_st * std::mem::size_of::<DecalStamp>()) as u64;
        }
        if clear || n_st > 0 {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("vfx decal stamps"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.decal_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if clear { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if n_st > 0 {
                rp.set_pipeline(&self.p_stamp);
                rp.set_bind_group(2, &self.frame_group, &[]);
                rp.set_vertex_buffer(0, self.stamp_buf.slice(..(n_st * 48) as u64));
                rp.draw(0..6, 0..n_st as u32);
            }
        }
        stats.decal_stamps = n_st as u32;

        // Lights and shockwaves: small instance lists, re-uploaded each frame.
        let lights = vfx.light_instances();
        let nl = lights.len().min(MAX_LIGHTS);
        if nl > 0 {
            queue.write_buffer(&self.light_buf, 0, bytemuck::cast_slice(&lights[..nl]));
            stats.uploaded_bytes += (nl * std::mem::size_of::<LightInst>()) as u64;
        }
        self.n_lights = nl as u32;
        let shocks = vfx.shock_instances();
        let ns = shocks.len().min(MAX_SHOCKWAVES);
        if ns > 0 {
            queue.write_buffer(&self.shock_buf, 0, bytemuck::cast_slice(&shocks[..ns]));
            stats.uploaded_bytes += (ns * std::mem::size_of::<ShockInst>()) as u64;
        }
        self.n_shocks = ns as u32;
        stats.lights = nl as u32;
        stats.shocks = ns as u32;
        self.stats = stats;
        vfx.end_frame();
    }

    /// Composite the decal accumulation texture (inside the HDR scene pass, after the map).
    pub fn draw_decals(&self, rp: &mut wgpu::RenderPass<'_>) {
        rp.set_pipeline(&self.p_decal);
        rp.set_bind_group(2, &self.frame_group, &[]);
        rp.set_bind_group(3, &self.decal_group, &[]);
        rp.draw(0..3, 0..1);
    }

    /// Lights illuminating the map (after decals, before bullets/particles). Returns draws issued.
    pub fn draw_lights(&self, rp: &mut wgpu::RenderPass<'_>) -> u32 {
        if self.n_lights == 0 {
            return 0;
        }
        rp.set_pipeline(&self.p_light);
        rp.set_bind_group(2, &self.frame_group, &[]);
        rp.set_vertex_buffer(0, self.light_buf.slice(..self.n_lights as u64 * 32));
        rp.draw(0..6, 0..self.n_lights);
        1
    }

    /// All live particles: a single indirect draw.
    pub fn draw_particles(&self, rp: &mut wgpu::RenderPass<'_>) {
        rp.set_pipeline(&self.p_particles);
        rp.set_bind_group(2, &self.frame_group, &[]);
        rp.set_bind_group(3, &self.sim.draw_group, &[]);
        rp.draw_indirect(&self.sim.args, 0);
    }

    /// Whether the distortion pass will do any work this frame.
    pub fn distortion_active(&self) -> bool {
        self.n_shocks > 0 || self.dist_dirty
    }

    /// Render active shockwaves into the half-res distortion buffer. Clears it
    /// when the last shockwave just ended, and does nothing while idle.
    pub fn encode_distortion(&mut self, encoder: &mut wgpu::CommandEncoder) -> u32 {
        if self.n_shocks == 0 && !self.dist_dirty {
            return 0;
        }
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("vfx distortion"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.dist_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let mut draws = 0;
        if self.n_shocks > 0 {
            rp.set_pipeline(&self.p_shock);
            rp.set_bind_group(2, &self.frame_group, &[]);
            rp.set_vertex_buffer(0, self.shock_buf.slice(..self.n_shocks as u64 * 32));
            rp.draw(0..6, 0..self.n_shocks);
            draws = 1;
        }
        // Stay "dirty" while waves exist so the buffer is rebuilt every frame;
        // one more clear happens after the last wave ends.
        self.dist_dirty = self.n_shocks > 0;
        draws
    }

    /// Emitter table re-upload (after `Vfx::set_tables`).
    pub fn upload_emitters(&self, queue: &wgpu::Queue, emitters: &[EmitterGpu]) {
        let mut table = vec![EmitterGpu::zeroed(); MAX_EMITTERS];
        for (i, e) in emitters.iter().take(MAX_EMITTERS).enumerate() {
            table[i] = *e;
        }
        queue.write_buffer(&self.emitter_buf, 0, bytemuck::cast_slice(&table));
    }

    /// Diagnostic only (feature `debug-readback`): blocking readback of
    /// `[free, alive_a, alive_b]`. The game never calls this; the pool
    /// invariant `free + alive(out) == capacity` is what the GPU smoke test checks.
    #[cfg(feature = "debug-readback")]
    pub fn debug_counters(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> [u32; 3] {
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx counters readback"),
            size: 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(&self.sim.counters, 0, &staging, 0, 16);
        queue.submit([enc.finish()]);
        staging.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let v: Vec<u32> = bytemuck::cast_slice(&staging.slice(..).get_mapped_range().expect("range")).to_vec();
        [v[0], v[1], v[2]]
    }

    pub fn decal_texture(&self) -> &wgpu::Texture {
        &self.decal_tex
    }

    pub fn dist_size(&self) -> (u32, u32) {
        self.dist_size
    }
}
