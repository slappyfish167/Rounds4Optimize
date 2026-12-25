//! The frame renderer: HDR scene -> bloom chain -> composite -> overlay.
//!
//! Draw calls per frame (independent of projectile count):
//! background, map, trails, projectiles, flashes, players (6) + bloom
//! (prefilter, 5 down, 5 up) + composite + text.

use bytemuck::{Pod, Zeroable};
use glam::Vec2;
use ss_sim::MAX_PLAYERS;
use ss_sim::world::World;
use wgpu::util::DeviceExt;

use crate::color::{OWNER_COLORS, Style, Theme, hex};
use crate::text::TextBatch;
use crate::visuals::Visuals;
use ss_vfx::juice::CameraFx;
use ss_vfx::{FrameParams, Quality, Vfx, VfxGpu};

pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const BLOOM_MIPS: usize = 6;
const MAX_ARCH: usize = 64;
const GLYPH_STRIDE: u64 = std::mem::size_of::<crate::text::GlyphInst>() as u64;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view: [f32; 4],
    screen: [f32; 4],
    t: [f32; 4],
    post: [f32; 4],
    post2: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Palette {
    owner: [[f32; 4]; OWNER_COLORS],
    arch: [[f32; 4]; MAX_ARCH],
    map_fill: [f32; 4],
    map_rim: [f32; 4],
    outline: [f32; 4],
    bg_a: [f32; 4],
    bg_b: [f32; 4],
    // Blob-pass theme data (see color.rs).
    // rgb = streak colour, a = streak amount
    map_fx: [f32; 4],
    // rgb = light shaft colour, a = shaft strength
    bg_shaft: [f32; 4],
    // x = shadow strength, y = shadow length (m), z = dust mote strength, w = shadow caster count
    style: [f32; 4],
    // x, y = map size (m), z = total rect count in `rects`, w = 1 for the layered-shapes backdrop
    info: [f32; 4],
    // Map rects (min.xy, max.xy): shadow casters first (those not touching the
    // arena edge), then the shell. Used for backdrop shadows and corner chamfers.
    rects: [[f32; 4]; MAX_RECTS],
    // Turn of each rect about its centre: cos, sin (1, 0 = upright).
    turns: [[f32; 4]; MAX_RECTS],
    // x = 1 for an open arena (no walls)
    arena: [f32; 4],
}

/// One map solid for the shaders: min.xy + max.xy before turning, then the turn about its
/// centre (cos, sin; 1, 0 = upright).
type MapBlock = [[f32; 4]; 2];

fn map_blocks(world: &World) -> impl Iterator<Item = MapBlock> + '_ {
    let tilted = world.map.tilted.iter().map(|t| {
        let (a, b) = (t.center - t.half, t.center + t.half);
        [[a.x, a.y, b.x, b.y], [t.rot.x, t.rot.y, 0.0, 0.0]]
    });
    tilted.chain(world.map.rects.iter().map(|r| [[r.min.x, r.min.y, r.max.x, r.max.y], [1.0, 0.0, 0.0, 0.0]]))
}

/// Max map rects mirrored into the palette for cosmetic shading.
const MAX_RECTS: usize = 32;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PlayerInst {
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
    d: [f32; 4],
    /// spawn scale, spawn glow, recent-damage HP fraction, unused
    e: [f32; 4],
    /// left foot.xy, right foot.xy, relative to the player position
    f: [f32; 4],
    /// free hand.xy, unused
    g: [f32; 4],
}

const PLAYER_STRIDE: u64 = std::mem::size_of::<PlayerInst>() as u64;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FlashInst {
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
}

/// Post-processing knobs (quality presets drive these in M3).
#[derive(Clone, Debug)]
pub struct PostSettings {
    pub chromatic_aberration: f32,
    pub bloom_intensity: f32,
    pub exposure: f32,
    pub grain: f32,
    pub vignette: f32,
    pub bloom_threshold: f32,
    pub bloom_knee: f32,
}

impl Default for PostSettings {
    fn default() -> Self {
        Self {
            chromatic_aberration: 0.0024,
            bloom_intensity: 0.8,
            exposure: 1.0,
            grain: 0.008,
            vignette: 0.5,
            bloom_threshold: 1.0,
            bloom_knee: 0.5,
        }
    }
}

/// Per-frame CPU timing / counts reported back to the overlay.
#[derive(Clone, Copy, Debug, Default)]
pub struct RenderStats {
    pub projectiles: u32,
    pub flashes: u32,
    pub draw_calls: u32,
    pub upload_bytes: u64,
}

struct ColumnBuffers {
    pos: wgpu::Buffer,
    prev: wgpu::Buffer,
    vel: wgpu::Buffer,
    anchor: wgpu::Buffer,
    radius: wgpu::Buffer,
    meta: wgpu::Buffer,
    capacity: usize,
}

struct Targets {
    width: u32,
    height: u32,
    hdr_view: wgpu::TextureView,
    bloom_views: Vec<wgpu::TextureView>,
    bloom_sizes: Vec<(u32, u32)>,
    /// bloom_src_groups[0] samples HDR; [i] samples bloom mip i-1 (for down) ...
    hdr_group: wgpu::BindGroup,
    mip_groups: Vec<wgpu::BindGroup>,
    composite_group: wgpu::BindGroup,
}

pub struct Renderer {
    pub output_format: wgpu::TextureFormat,
    pub post: PostSettings,
    /// Accessibility: strength of the white flash on damaged players (0..1).
    pub flash_scale: f32,
    /// Map skin; change with [`Renderer::set_theme`].
    pub theme: Theme,
    pub stats: RenderStats,
    globals_buf: wgpu::Buffer,
    palette_buf: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    tex_bgl: wgpu::BindGroupLayout,
    composite_bgl: wgpu::BindGroupLayout,
    linear_sampler: wgpu::Sampler,
    font_group: wgpu::BindGroup,
    // pipelines
    p_background: wgpu::RenderPipeline,
    p_rect: wgpu::RenderPipeline,
    p_trail: wgpu::RenderPipeline,
    p_projectile: wgpu::RenderPipeline,
    p_flash: wgpu::RenderPipeline,
    p_player: wgpu::RenderPipeline,
    p_player_ldr: wgpu::RenderPipeline,
    p_prefilter: wgpu::RenderPipeline,
    p_down: wgpu::RenderPipeline,
    p_up: wgpu::RenderPipeline,
    p_composite: wgpu::RenderPipeline,
    p_text: wgpu::RenderPipeline,
    // buffers
    rect_buf: wgpu::Buffer,
    rect_count: u32,
    cols: ColumnBuffers,
    player_buf: wgpu::Buffer,
    flash_buf: wgpu::Buffer,
    flash_cap: usize,
    flash_scratch: Vec<FlashInst>,
    text_buf: wgpu::Buffer,
    text_cap: usize,
    pub text: TextBatch,
    targets: Targets,
    manual_srgb: bool,
    pub timer: Option<crate::timer::GpuTimer>,
    /// Sim tick whose projectile columns are currently on the GPU.
    uploaded_tick: Option<(u64, usize)>,
    /// VFX (M3): CPU state (events, juice, budget, presets) and its GPU passes.
    pub vfx: Vfx,
    /// World entities + screen UI (cards, votes, panels).
    pub extras: crate::ui::Extras,
    /// Player looks from the character creator (and the creator's own preview).
    pub avatar: crate::avatar::AvatarDraw,
    scene_layout: wgpu::PipelineLayout,
    /// Accepted mod bullet styles (`name_hash`), slot = index + 1.
    style_hashes: Vec<u32>,
    vfx_gpu: VfxGpu,
    /// Bloom chain depth / base-resolution divisor currently in use (from the quality preset).
    bloom_levels: usize,
    bloom_div: u32,
    /// Trail-length factor currently baked into the palette uniform.
    trail_scale: f32,
    /// Hit-stop re-presents the last HDR frame; false until one full frame exists.
    have_frame: bool,
    last_round: u32,
    last_ending: bool,
    last_players: usize,
}

fn additive() -> wgpu::BlendState {
    let c = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::BlendState { color: c, alpha: c }
}

#[allow(clippy::too_many_arguments)]
fn make_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    vs: &str,
    fs: &str,
    buffers: &[Option<wgpu::VertexBufferLayout>],
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState { module, entry_point: Some(vs), compilation_options: Default::default(), buffers },
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn instance_layout(stride: u64, attrs: &[wgpu::VertexAttribute]) -> wgpu::VertexBufferLayout<'_> {
    wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Instance, attributes: attrs }
}

impl Renderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        world: &World,
    ) -> Self {
        Self::new_with_quality(device, queue, output_format, width, height, world, Quality::High)
    }

    /// Like [`Renderer::new`] with an explicit VFX quality preset.
    pub fn new_with_quality(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        world: &World,
        quality: Quality,
    ) -> Self {
        let manual_srgb = !output_format.is_srgb();
        let scene_src = crate::mod_shaders::scene_source(crate::mod_shaders::DEFAULT_STYLES);
        let post_src = concat!(include_str!("shaders/common.wgsl"), include_str!("shaders/post.wgsl"));
        let scene = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene"),
            source: wgpu::ShaderSource::Wgsl(scene_src.as_str().into()),
        });
        let post = device
            .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("post"), source: wgpu::ShaderSource::Wgsl(post_src.into()) });

        let uniform_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let samp_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let globals_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[uniform_entry(0), uniform_entry(1)],
        });
        let tex_bgl = device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("tex"), entries: &[tex_entry(0), samp_entry(1)] });
        let composite_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("composite"),
            // 0 = HDR scene, 1 = sampler, 2 = bloom, 3 = VFX distortion offsets.
            entries: &[tex_entry(0), samp_entry(1), tex_entry(2), tex_entry(3)],
        });

        let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let theme = Theme::DEFAULT;
        let palette = Self::build_palette(world, &theme, 1.0, &[]);
        let palette_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("palette"),
            contents: bytemuck::bytes_of(&palette),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: palette_buf.as_entire_binding() },
            ],
        });

        let scene_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene"),
            bind_group_layouts: &[Some(&globals_bgl)],
            immediate_size: 0,
        });
        let tex_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tex"),
            bind_group_layouts: &[Some(&globals_bgl), Some(&tex_bgl)],
            immediate_size: 0,
        });
        let composite_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("composite"),
            bind_group_layouts: &[Some(&globals_bgl), Some(&composite_bgl)],
            immediate_size: 0,
        });

        // Projectile columns: one instance buffer per SoA column (zero-repack upload).
        let proj_attrs = [
            wgpu::vertex_attr_array![0 => Float32x2],
            wgpu::vertex_attr_array![1 => Float32x2],
            wgpu::vertex_attr_array![2 => Float32x2],
            wgpu::vertex_attr_array![3 => Float32x2],
        ];
        let radius_attr = wgpu::vertex_attr_array![4 => Float32];
        let meta_attr = wgpu::vertex_attr_array![5 => Uint32];
        let proj_buffers = [
            Some(instance_layout(8, &proj_attrs[0])),
            Some(instance_layout(8, &proj_attrs[1])),
            Some(instance_layout(8, &proj_attrs[2])),
            Some(instance_layout(8, &proj_attrs[3])),
            Some(instance_layout(4, &radius_attr)),
            Some(instance_layout(4, &meta_attr)),
        ];
        let rect_attr = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
        let player_attr = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4];
        let flash_attr = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];
        let text_attr = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x2];

        let premul = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let p_background =
            make_pipeline(device, "background", &scene_layout, &scene, "vs_background", "fs_background", &[], HDR_FORMAT, None);
        let p_rect = make_pipeline(
            device,
            "rect",
            &scene_layout,
            &scene,
            "vs_rect",
            "fs_rect",
            &[Some(instance_layout(32, &rect_attr))],
            HDR_FORMAT,
            premul,
        );
        let p_trail =
            make_pipeline(device, "trail", &scene_layout, &scene, "vs_trail", "fs_trail", &proj_buffers, HDR_FORMAT, Some(additive()));
        let p_projectile = make_pipeline(
            device,
            "projectile",
            &scene_layout,
            &scene,
            "vs_projectile",
            "fs_projectile",
            &proj_buffers,
            HDR_FORMAT,
            Some(additive()),
        );
        let p_flash = make_pipeline(
            device,
            "flash",
            &scene_layout,
            &scene,
            "vs_flash",
            "fs_flash",
            &[Some(instance_layout(48, &flash_attr))],
            HDR_FORMAT,
            Some(additive()),
        );
        let p_player = make_pipeline(
            device,
            "player",
            &scene_layout,
            &scene,
            "vs_player",
            "fs_player",
            &[Some(instance_layout(PLAYER_STRIDE, &player_attr))],
            HDR_FORMAT,
            premul,
        );
        let p_player_ldr = make_pipeline(
            device,
            "player_ldr",
            &scene_layout,
            &scene,
            "vs_player",
            "fs_player_ldr",
            &[Some(instance_layout(PLAYER_STRIDE, &player_attr))],
            output_format,
            premul,
        );
        let p_prefilter =
            make_pipeline(device, "bloom_prefilter", &tex_layout, &post, "vs_fullscreen", "fs_bloom_prefilter", &[], HDR_FORMAT, None);
        let p_down = make_pipeline(device, "bloom_down", &tex_layout, &post, "vs_fullscreen", "fs_bloom_down", &[], HDR_FORMAT, None);
        let p_up = make_pipeline(device, "bloom_up", &tex_layout, &post, "vs_fullscreen", "fs_bloom_up", &[], HDR_FORMAT, Some(additive()));
        let p_composite =
            make_pipeline(device, "composite", &composite_layout, &post, "vs_fullscreen", "fs_composite", &[], output_format, None);
        let p_text = make_pipeline(
            device,
            "text",
            &tex_layout,
            &post,
            "vs_text",
            "fs_text",
            &[Some(instance_layout(GLYPH_STRIDE, &text_attr))],
            output_format,
            premul,
        );

        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // Font atlas.
        let atlas = crate::text::build_atlas();
        let font_tex = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("font"),
                size: wgpu::Extent3d { width: crate::text::ATLAS_W, height: crate::text::ATLAS_H, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &atlas,
        );
        let font_view = font_tex.create_view(&Default::default());
        let font_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("font"),
            layout: &tex_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&font_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&linear_sampler) },
            ],
        });

        // Static map geometry.
        let (rects, rect_buf) = Self::map_geometry(device, world);
        let cols = Self::column_buffers(device, world.projectiles.capacity());
        let player_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("players"),
            size: PLAYER_STRIDE * MAX_PLAYERS as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let flash_cap = 8192;
        let flash_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("flashes"),
            size: 48 * flash_cap as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let text_cap = 8192;
        let text_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("text"),
            size: GLYPH_STRIDE * text_cap as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // VFX: particle pool, decals, lights, distortion.
        let (vfx, vfx_gpu) = Self::new_vfx(device, queue, world, &rects, width, height, quality);
        let bloom_levels = vfx.params.bloom_levels.min(BLOOM_MIPS);
        let bloom_div = vfx.params.bloom_div;
        let targets =
            Self::create_targets(device, &tex_bgl, &composite_bgl, &linear_sampler, vfx_gpu.distortion_view(), width, height, bloom_div);
        let extras = crate::ui::Extras::new(device, &scene_layout, HDR_FORMAT, output_format);
        let avatar = crate::avatar::AvatarDraw::new(device, &scene_layout, output_format);
        Self {
            output_format,
            post: PostSettings::default(),
            flash_scale: 1.0,
            stats: RenderStats::default(),
            globals_buf,
            palette_buf,
            theme,
            globals_group,
            tex_bgl,
            composite_bgl,
            linear_sampler,
            font_group,
            p_background,
            p_rect,
            p_trail,
            p_projectile,
            p_flash,
            p_player,
            p_player_ldr,
            p_prefilter,
            p_down,
            p_up,
            p_composite,
            p_text,
            rect_buf,
            rect_count: rects.len() as u32,
            cols,
            player_buf,
            flash_buf,
            flash_cap,
            flash_scratch: Vec::with_capacity(flash_cap),
            text_buf,
            text_cap,
            text: TextBatch::with_capacity(text_cap),
            targets,
            manual_srgb,
            timer: None,
            uploaded_tick: None,
            vfx,
            extras,
            avatar,
            scene_layout,
            style_hashes: Vec::new(),
            vfx_gpu,
            bloom_levels,
            bloom_div,
            trail_scale: 1.0,
            have_frame: false,
            last_round: world.round,
            last_ending: false,
            last_players: 0,
        }
    }

    /// Every solid as (rect, turn), in draw order: tilted blocks first, so the flat ones
    /// cover the ends sunk into them.
    fn map_geometry(device: &wgpu::Device, world: &World) -> (Vec<MapBlock>, wgpu::Buffer) {
        let rects: Vec<MapBlock> = map_blocks(world).collect();
        let rect_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("rects"),
            contents: bytemuck::cast_slice(&rects),
            usage: wgpu::BufferUsages::VERTEX,
        });
        (rects, rect_buf)
    }

    fn column_buffers(device: &wgpu::Device, cap: usize) -> ColumnBuffers {
        let col = |label: &str, stride: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: stride * cap as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        ColumnBuffers {
            pos: col("p.pos", 8),
            prev: col("p.prev", 8),
            vel: col("p.vel", 8),
            anchor: col("p.anchor", 8),
            radius: col("p.radius", 4),
            meta: col("p.meta", 4),
            capacity: cap,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn new_vfx(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world: &World,
        rects: &[MapBlock],
        width: u32,
        height: u32,
        quality: Quality,
    ) -> (Vfx, VfxGpu) {
        let mut vfx = Vfx::new(quality);
        let owner_rgb: Vec<[f32; 3]> = Style::owners()
            .iter()
            .map(|c| {
                let l = hex(*c);
                [l[0], l[1], l[2]]
            })
            .collect();
        vfx.set_owner_colors(&owner_rgb);
        vfx.set_arena(world.map.size);
        let vfx_gpu = VfxGpu::new(
            device,
            queue,
            HDR_FORMAT,
            world.map.size,
            rects,
            width,
            height,
            vfx.params.particle_capacity,
            &vfx.emitter_table(),
        );
        (vfx, vfx_gpu)
    }

    /// Point this renderer at a new world (new match or map) without recompiling
    /// shaders: leaves it in the state [`Renderer::new_with_quality`] would build for
    /// `world`, except that the compiled pipelines, mod bullet styles, theme and GPU
    /// timer are kept. Rebuilding the whole renderer compiled every pipeline again,
    /// which was most of the hitch between matches.
    ///
    /// Map geometry, projectile column buffers, the VFX state and particle pool,
    /// and the render targets are rebuilt; mod VFX definitions must be loaded again
    /// ([`Renderer::load_vfx`]), exactly as after `new_with_quality`.
    pub fn reset_for_world(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world: &World,
        width: u32,
        height: u32,
        quality: Quality,
    ) {
        let (rects, rect_buf) = Self::map_geometry(device, world);
        self.rect_buf = rect_buf;
        self.rect_count = rects.len() as u32;
        if world.projectiles.capacity() != self.cols.capacity {
            self.cols = Self::column_buffers(device, world.projectiles.capacity());
        }
        let (vfx, vfx_gpu) = Self::new_vfx(device, queue, world, &rects, width, height, quality);
        self.bloom_levels = vfx.params.bloom_levels.min(BLOOM_MIPS);
        self.vfx = vfx;
        self.vfx_gpu = vfx_gpu;
        // Also clears `have_frame` and takes `bloom_div` from the new VFX params.
        self.rebuild_targets(device, width, height);
        self.post = PostSettings::default();
        self.flash_scale = 1.0;
        self.stats = RenderStats::default();
        self.trail_scale = 1.0;
        self.uploaded_tick = None;
        self.last_round = world.round;
        self.last_ending = false;
        self.last_players = 0;
        self.text.clear();
        self.extras.ui.clear();
        self.refresh_palette(queue, world);
    }

    /// Compile validated mod bullet styles into the projectile shader. Returns
    /// problems (rejected snippets); on any failure the built-in look is kept.
    pub fn set_bullet_styles(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world: &World,
        snippets: &[(String, String)],
    ) -> Vec<String> {
        let set = crate::mod_shaders::build_styles(snippets);
        let mut errors = set.errors;
        let src = crate::mod_shaders::scene_source(&set.code);
        // Validate the composed module before it reaches wgpu (which would panic on errors).
        let (src, hashes) = match crate::mod_shaders::naga_check(&src) {
            Ok(()) => (src, set.hashes),
            Err(e) => {
                errors.push(format!("bullet styles disabled: composed shader failed validation: {e}"));
                (crate::mod_shaders::scene_source(crate::mod_shaders::DEFAULT_STYLES), Vec::new())
            }
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene+styles"),
            source: wgpu::ShaderSource::Wgsl(src.as_str().into()),
        });
        let attrs = [
            wgpu::vertex_attr_array![0 => Float32x2],
            wgpu::vertex_attr_array![1 => Float32x2],
            wgpu::vertex_attr_array![2 => Float32x2],
            wgpu::vertex_attr_array![3 => Float32x2],
        ];
        let radius_attr = wgpu::vertex_attr_array![4 => Float32];
        let meta_attr = wgpu::vertex_attr_array![5 => Uint32];
        let buffers = [
            Some(instance_layout(8, &attrs[0])),
            Some(instance_layout(8, &attrs[1])),
            Some(instance_layout(8, &attrs[2])),
            Some(instance_layout(8, &attrs[3])),
            Some(instance_layout(4, &radius_attr)),
            Some(instance_layout(4, &meta_attr)),
        ];
        self.p_projectile = make_pipeline(
            device,
            "projectile+styles",
            &self.scene_layout,
            &module,
            "vs_projectile",
            "fs_projectile",
            &buffers,
            HDR_FORMAT,
            Some(additive()),
        );
        self.style_hashes = hashes;
        self.refresh_palette(queue, world);
        errors
    }

    /// Load VFX definition sources `(label, ron)` over the built-ins and upload
    /// the emitter table. Returns problems (bad entries are skipped).
    pub fn load_vfx(&mut self, queue: &wgpu::Queue, sources: &[(String, String)]) -> Vec<String> {
        let errors = self.vfx.load_sources(sources);
        self.vfx_gpu.upload_emitters(queue, &self.vfx.emitter_table());
        errors
    }

    /// Re-upload the emitter table after editing emitters (VFX editor).
    pub fn upload_emitters(&self, queue: &wgpu::Queue) {
        self.vfx_gpu.upload_emitters(queue, &self.vfx.emitter_table());
    }

    /// Number of active mod bullet styles.
    pub fn bullet_style_count(&self) -> usize {
        self.style_hashes.len()
    }

    /// The world switched maps mid-match (map rotation, or a rollback across a
    /// fight): rebuild the map geometry and the arena mapping, keep everything else.
    pub fn set_map(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, world: &World) {
        let (rects, rect_buf) = Self::map_geometry(device, world);
        self.rect_buf = rect_buf;
        self.rect_count = rects.len() as u32;
        self.vfx.set_arena(world.map.size);
        self.vfx_gpu.set_map(world.map.size, &rects);
        self.refresh_palette(queue, world);
    }

    fn build_palette(world: &World, theme: &Theme, trail_scale: f32, styles: &[u32]) -> Palette {
        let owner = Style::owners().map(hex);
        let mut arch = [[0.0; 4]; MAX_ARCH];
        for (i, a) in world.archetypes.iter().take(MAX_ARCH).enumerate() {
            // x = trail seconds, scaled by the VFX budget (shorter trails under load).
            // w = mod bullet-style slot (0 = built-in look).
            let slot = styles.iter().position(|&h| h != 0 && h == a.style).map_or(0.0, |k| (k + 1) as f32);
            arch[i] = [a.trail * trail_scale, a.glow, a.radius, slot];
        }
        // The arena shell is lit from outside, so only interior rects cast shadows:
        // they are listed first, the shell after them.
        let size = world.map.size;
        let mut rects = [[0.0; 4]; MAX_RECTS];
        let mut turns = [[0.0; 4]; MAX_RECTS];
        // An open arena has no shell: everything casts.
        let touches_edge = |[r, t]: &MapBlock| {
            !world.map.open && t[0] == 1.0 && (r[0] <= 0.01 || r[1] <= 0.01 || r[2] >= size.x - 0.01 || r[3] >= size.y - 0.01)
        };
        let (mut n, mut casters) = (0, 0);
        for pass_edges in [false, true] {
            for [r, t] in map_blocks(world).filter(|b| touches_edge(b) == pass_edges) {
                if n < MAX_RECTS {
                    rects[n] = r;
                    turns[n] = t;
                    n += 1;
                    casters += !pass_edges as usize;
                }
            }
        }
        let with_a = |c: [f32; 4], a: f32| [c[0], c[1], c[2], a];
        // [backdrop dark, mid, light, block dark, mid, light]: per map for the shapes theme.
        let fam = theme.colors_for(world.map_index);
        Palette {
            owner,
            arch,
            map_fill: hex(fam[4]),
            map_rim: hex(fam[5]),
            outline: hex(Style::INK),
            bg_a: hex(fam[1]),
            bg_b: hex(fam[0]),
            // Classic: streak colour + amount. Shapes: the dark block shade.
            map_fx: with_a(hex(fam[3]), theme.streaks),
            // Classic: light shaft colour + strength. Shapes: the light shade.
            bg_shaft: with_a(hex(fam[2]), theme.shaft_strength),
            style: [theme.shadow_strength, 7.0, 1.0 - theme.shapes, casters as f32],
            info: [size.x, size.y, n as f32, theme.shapes],
            rects,
            turns,
            arena: [world.map.open as u8 as f32, 0.0, 0.0, 0.0],
        }
    }

    /// Re-upload archetype visual traits (call after cards change archetypes).
    pub fn refresh_palette(&self, queue: &wgpu::Queue, world: &World) {
        queue.write_buffer(
            &self.palette_buf,
            0,
            bytemuck::bytes_of(&Self::build_palette(world, &self.theme, self.trail_scale, &self.style_hashes)),
        );
    }

    /// Re-read the owner palette (after `Style::set_colorblind`): bullets, VFX, players.
    pub fn refresh_owner_colors(&mut self, queue: &wgpu::Queue, world: &World) {
        let owner_rgb: Vec<[f32; 3]> = Style::owners()
            .iter()
            .map(|c| {
                let l = hex(*c);
                [l[0], l[1], l[2]]
            })
            .collect();
        self.vfx.set_owner_colors(&owner_rgb);
        self.refresh_palette(queue, world);
    }

    /// Re-skin the map (blocks, backdrop, light) by data.
    pub fn set_theme(&mut self, queue: &wgpu::Queue, world: &World, theme: Theme) {
        self.theme = theme;
        self.refresh_palette(queue, world);
    }

    #[allow(clippy::too_many_arguments)]
    fn create_targets(
        device: &wgpu::Device,
        tex_bgl: &wgpu::BindGroupLayout,
        composite_bgl: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        distortion: &wgpu::TextureView,
        width: u32,
        height: u32,
        bloom_div: u32,
    ) -> Targets {
        let (width, height) = (width.max(1), height.max(1));
        let tex = |label: &str, w: u32, h: u32| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: HDR_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let hdr_view = tex("hdr", width, height);
        let mut bloom_views = Vec::new();
        let mut bloom_sizes = Vec::new();
        let (mut w, mut h) = (width / bloom_div.max(1), height / bloom_div.max(1));
        for i in 0..BLOOM_MIPS {
            bloom_views.push(tex(&format!("bloom{i}"), w, h));
            bloom_sizes.push((w.max(1), h.max(1)));
            w /= 2;
            h /= 2;
        }
        let group = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("src"),
                layout: tex_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                ],
            })
        };
        let hdr_group = group(&hdr_view);
        let mip_groups = bloom_views.iter().map(group).collect();
        let composite_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composite"),
            layout: composite_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&hdr_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&bloom_views[0]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(distortion) },
            ],
        });
        Targets { width, height, hdr_view, bloom_views, bloom_sizes, hdr_group, mip_groups, composite_group }
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if width == self.targets.width && height == self.targets.height {
            return;
        }
        self.vfx_gpu.resize(device, width, height);
        self.rebuild_targets(device, width, height);
    }

    fn rebuild_targets(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.bloom_div = self.vfx.params.bloom_div;
        self.targets = Self::create_targets(
            device,
            &self.tex_bgl,
            &self.composite_bgl,
            &self.linear_sampler,
            self.vfx_gpu.distortion_view(),
            width,
            height,
            self.bloom_div,
        );
        self.have_frame = false;
    }

    pub fn size(&self) -> (u32, u32) {
        (self.targets.width, self.targets.height)
    }

    /// World -> clip transform that fits the arena into the viewport.
    /// This is the *un-shaken* camera: input (mouse aim) must use it.
    fn camera(&self, world: &World) -> ([f32; 4], f32) {
        self.camera_with(world, CameraFx::NONE)
    }

    /// Camera with VFX shake / punch zoom applied. Every render pass reads the
    /// resulting view through the same `Globals` (and the VFX frame uniform),
    /// so all layers move together.
    fn camera_with(&self, world: &World, fx: CameraFx) -> ([f32; 4], f32) {
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        let size = world.map.size;
        let ppm = (w / size.x).min(h / size.y);
        let centre = size * 0.5 + fx.offset;
        let sx = 2.0 * ppm / w * fx.zoom;
        let sy = 2.0 * ppm / h * fx.zoom;
        ([sx, sy, -centre.x * sx, -centre.y * sy], ppm * fx.zoom)
    }

    /// Track round changes for decals / camera punch (cosmetic only).
    fn sync_vfx(&mut self, world: &World) {
        if world.round != self.last_round {
            self.last_round = world.round;
            self.vfx.on_new_round();
        }
        let ending = matches!(world.phase, ss_sim::world::RoundPhase::Ending { .. });
        if ending && !self.last_ending {
            let focus = match world.phase {
                ss_sim::world::RoundPhase::Ending { winner: ss_sim::world::Winner::Player(w), .. } => {
                    world.players.get(w as usize).map_or(world.map.size * 0.5, |p| p.pos)
                }
                // A team: the first surviving member.
                ss_sim::world::RoundPhase::Ending { winner: ss_sim::world::Winner::Team(t), .. } => {
                    world.players.iter().find(|p| p.team == t && p.alive).map_or(world.map.size * 0.5, |p| p.pos)
                }
                _ => world.map.size * 0.5,
            };
            self.vfx.on_round_end(focus);
        }
        self.last_ending = ending;
    }

    /// Apply quality-preset / budget changes that need GPU-side work.
    fn apply_quality(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, world: &World) {
        if self.vfx.params.bloom_div != self.bloom_div {
            let (w, h) = (self.targets.width, self.targets.height);
            self.rebuild_targets(device, w, h);
        }
        let dropped = self.vfx.budget.bloom_levels_dropped();
        self.bloom_levels = self.vfx.params.bloom_levels.saturating_sub(dropped).clamp(2, BLOOM_MIPS);
        // Shorter bullet trails under load (palette carries trail seconds).
        let ts = self.vfx.budget.trail_factor();
        if (ts - self.trail_scale).abs() > 0.04 {
            self.trail_scale = ts;
            queue.write_buffer(&self.palette_buf, 0, bytemuck::bytes_of(&Self::build_palette(world, &self.theme, ts, &self.style_hashes)));
        }
    }

    /// Hit-stop: re-present the last HDR + bloom result (no sim read, no scene
    /// pass), so the picture freezes while the sim keeps ticking untouched.
    fn render_frozen(&mut self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, output: &wgpu::TextureView) {
        self.extras.upload(queue);
        self.avatar.upload(queue);
        let nt = self.text.len().min(self.text_cap);
        if nt > 0 {
            queue.write_buffer(&self.text_buf, 0, bytemuck::cast_slice(&self.text.instances()[..nt]));
        }
        let t = &self.targets;
        let np = self.last_players;
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("composite (hit-stop)"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: self.timer.as_ref().map(|t| wgpu::RenderPassTimestampWrites {
                query_set: &t.set,
                beginning_of_pass_write_index: Some(0),
                end_of_pass_write_index: Some(1),
            }),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_bind_group(0, &self.globals_group, &[]);
        rp.set_pipeline(&self.p_composite);
        rp.set_bind_group(1, &t.composite_group, &[]);
        rp.draw(0..3, 0..1);
        if np > 0 {
            rp.set_pipeline(&self.p_player_ldr);
            rp.set_vertex_buffer(0, self.player_buf.slice(..np as u64 * PLAYER_STRIDE));
            rp.draw(0..6, 0..np as u32);
            self.avatar.draw_world(&mut rp);
        }
        self.extras.draw_ui(&mut rp);
        self.avatar.draw_ui(&mut rp);
        if nt > 0 {
            rp.set_pipeline(&self.p_text);
            rp.set_bind_group(1, &self.font_group, &[]);
            rp.set_vertex_buffer(0, self.text_buf.slice(..nt as u64 * GLYPH_STRIDE));
            rp.draw(0..6, 0..nt as u32);
        }
        drop(rp);
        if let Some(timer) = self.timer.as_mut() {
            timer.resolve(encoder);
        }
    }

    /// Record a full frame into `encoder`, targeting `output` (must have `output_format`).
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        world: &World,
        vis: &Visuals,
        alpha: f32,
    ) {
        ss_core::zone!("render: encode");
        self.sync_vfx(world);
        if self.have_frame && self.vfx.hitstop_active() {
            self.render_frozen(queue, encoder, output);
            return;
        }
        self.apply_quality(device, queue, world);
        let cam_fx = self.vfx.camera_fx(world.map.size * 0.5);
        let (view, ppm) = self.camera_with(world, cam_fx);
        let (w, h) = (self.targets.width as f32, self.targets.height as f32);
        let p = &self.post;
        let dens = Self::density(world.projectiles.len());
        self.vfx.set_density(dens);
        let bloom_k = self.vfx.params.bloom_mult * self.vfx.budget.bloom_factor();
        let ca = p.chromatic_aberration + self.vfx.juice.pulse() * 0.005;
        let globals = Globals {
            view,
            screen: [w, h, 1.0 / w, 1.0 / h],
            t: [vis.time, alpha, ppm, dens],
            // Cosmetic auto-exposure: bloom and exposure back off as the arena fills.
            post: [ca, p.bloom_intensity * bloom_k * (0.25 + 0.75 * dens), p.exposure * (0.7 + 0.3 * dens), p.grain],
            post2: [p.vignette, p.bloom_threshold, p.bloom_knee, if self.manual_srgb { 1.0 } else { 0.0 }],
        };
        queue.write_buffer(&self.globals_buf, 0, bytemuck::bytes_of(&globals));
        let mut upload = std::mem::size_of::<Globals>() as u64;

        // Projectile columns: raw memcpy of the sim's SoA columns.
        let pool = &world.projectiles;
        let n = pool.len().min(self.cols.capacity);
        // Bullets are interpolated on the GPU from (prev, pos), so the columns only
        // change when the sim ticked. Frames without a new tick skip the upload.
        let fresh = self.uploaded_tick != Some((world.tick, n));
        if n > 0 && fresh {
            self.uploaded_tick = Some((world.tick, n));
            let c = &self.cols;
            queue.write_buffer(&c.pos, 0, bytemuck::cast_slice(&pool.pos[..n]));
            queue.write_buffer(&c.prev, 0, bytemuck::cast_slice(&pool.prev[..n]));
            queue.write_buffer(&c.vel, 0, bytemuck::cast_slice(&pool.vel[..n]));
            queue.write_buffer(&c.anchor, 0, bytemuck::cast_slice(&pool.anchor[..n]));
            queue.write_buffer(&c.radius, 0, bytemuck::cast_slice(&pool.radius[..n]));
            queue.write_buffer(&c.meta, 0, bytemuck::cast_slice(&pool.meta[..n]));
            upload += n as u64 * 40;
        }

        // Players.
        let mut players = [PlayerInst::zeroed(); MAX_PLAYERS];
        let mut np = 0;
        self.avatar.clear_world();
        for pl in world.players.iter().take(MAX_PLAYERS) {
            if !pl.alive {
                continue;
            }
            let a = &vis.players[pl.index as usize % MAX_PLAYERS];
            let pos = pl.prev.lerp(pl.pos, alpha);
            let sc = a.scale() * pl.size;
            let col = hex(Style::owner(pl.index as usize));
            let block_cd = (pl.block_cooldown / pl.tuning.block_cooldown.max(0.01)).clamp(0.0, 1.0);
            // Cloaked: a negative `c.w` is the visibility (a faint shimmer that fades back
            // in over the last 0.3 s); the shader drops the hit flash meanwhile.
            let flash = if pl.cloak > 0.0 { -(0.1 + 0.9 * (1.0 - pl.cloak / 0.3).clamp(0.0, 1.0)) } else { a.hit_flash * self.flash_scale };
            // A creator look replaces the stock face (the shader skips its eyes and mouth).
            let custom = self.avatar.has_look(pl.index as usize);
            if custom {
                let vis = if flash < 0.0 { -flash } else { 1.0 };
                let pose = crate::avatar::Pose::new(pos, sc, pl.aim, a, vis, col);
                self.avatar.push_player(pl.index as usize, &pose, a.lean, a.blink.max(0.0), 0.0);
            }
            players[np] = PlayerInst {
                a: [pos.x, pos.y, sc.x, sc.y],
                b: [pl.aim.x, pl.aim.y, a.lean, a.recoil],
                c: [col[0], col[1], col[2], flash],
                d: [(pl.hp / pl.max_hp).clamp(0.0, 1.0), a.shield, a.blink, block_cd],
                e: [
                    a.spawn_scale(),
                    a.spawn_glow() * self.flash_scale,
                    a.hp_lag,
                    if custom { self.avatar.bar_height(pl.index as usize, sc.y) } else { 0.0 },
                ],
                f: a.feet(),
                g: [a.hand.x, a.hand.y, 0.0, 0.0],
            };
            np += 1;
        }
        if np > 0 {
            queue.write_buffer(&self.player_buf, 0, bytemuck::cast_slice(&players[..np]));
            upload += np as u64 * PLAYER_STRIDE;
        }

        // Flashes.
        self.flash_scratch.clear();
        for f in vis.flashes.iter().take(self.flash_cap) {
            self.flash_scratch.push(FlashInst {
                a: [f.pos.x, f.pos.y, f.radius, (f.age / f.life).clamp(0.0, 1.0)],
                b: [f.color[0], f.color[1], f.color[2], f.kind as f32],
                c: [f.dir.x, f.dir.y, f.intensity, f.seed],
            });
        }
        let nf = self.flash_scratch.len();
        if nf > 0 {
            queue.write_buffer(&self.flash_buf, 0, bytemuck::cast_slice(&self.flash_scratch));
            upload += nf as u64 * 48;
        }

        // Text.
        let nt = self.text.len().min(self.text_cap);
        if nt > 0 {
            queue.write_buffer(&self.text_buf, 0, bytemuck::cast_slice(&self.text.instances()[..nt]));
            upload += nt as u64 * GLYPH_STRIDE;
        }

        let mut draws = 0u32;
        self.extras.build_world(world, alpha);
        self.extras.upload(queue);
        self.avatar.upload(queue);
        // ---- VFX compute (spawn/update/compact), decal stamps, light + shockwave lists.
        // Particles fade/shrink/desaturate with the bullet density *and* with how many
        // particles are alive (CPU estimate; the GPU never reports back).
        let particle_dens = (60_000.0 / self.vfx.live_estimate().max(1) as f32).sqrt().clamp(0.15, 1.0);
        let fp = FrameParams { view, width: w, height: h, ppm, time: vis.time, dt: self.vfx.dt(), density: dens.min(particle_dens) };
        self.vfx_gpu.prepare(device, queue, encoder, &mut self.vfx, &fp);
        upload += self.vfx_gpu.stats.uploaded_bytes;
        // ---- HDR scene pass.
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.targets.hdr_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: self.timer.as_ref().map(|t| wgpu::RenderPassTimestampWrites {
                    query_set: &t.set,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: None,
                }),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_bind_group(0, &self.globals_group, &[]);
            rp.set_pipeline(&self.p_background);
            rp.draw(0..3, 0..1);
            rp.set_pipeline(&self.p_rect);
            rp.set_vertex_buffer(0, self.rect_buf.slice(..));
            rp.draw(0..6, 0..self.rect_count);
            draws += 2;
            // VFX layers that sit under the bullets: decals, lights, then particles,
            // so owner-coloured bullet cores always stay readable on top.
            if self.vfx.params.decals {
                self.vfx_gpu.draw_decals(&mut rp);
                draws += 1;
            }
            draws += self.vfx_gpu.draw_lights(&mut rp);
            self.vfx_gpu.draw_particles(&mut rp);
            draws += 1;
            if n > 0 {
                let c = &self.cols;
                let bytes8 = n as u64 * 8;
                let bytes4 = n as u64 * 4;
                rp.set_vertex_buffer(0, c.pos.slice(..bytes8));
                rp.set_vertex_buffer(1, c.prev.slice(..bytes8));
                rp.set_vertex_buffer(2, c.vel.slice(..bytes8));
                rp.set_vertex_buffer(3, c.anchor.slice(..bytes8));
                rp.set_vertex_buffer(4, c.radius.slice(..bytes4));
                rp.set_vertex_buffer(5, c.meta.slice(..bytes4));
                rp.set_pipeline(&self.p_trail);
                rp.draw(0..6, 0..n as u32);
                rp.set_pipeline(&self.p_projectile);
                rp.draw(0..6, 0..n as u32);
                draws += 2;
            }
            if nf > 0 {
                rp.set_pipeline(&self.p_flash);
                rp.set_vertex_buffer(0, self.flash_buf.slice(..nf as u64 * 48));
                rp.draw(0..6, 0..nf as u32);
                draws += 1;
            }
            draws += self.extras.draw_world(&mut rp);
            if np > 0 {
                rp.set_pipeline(&self.p_player);
                rp.set_vertex_buffer(0, self.player_buf.slice(..np as u64 * PLAYER_STRIDE));
                rp.draw(0..6, 0..np as u32);
                draws += 1;
            }
        }

        // ---- Distortion: shockwaves into the half-res offset buffer (skipped when idle).
        draws += self.vfx_gpu.encode_distortion(encoder);

        // ---- Bloom: prefilter into mip0, downsample chain, then upsample-add back.
        let t = &self.targets;
        let fullscreen_pass = |encoder: &mut wgpu::CommandEncoder,
                               label: &str,
                               target: &wgpu::TextureView,
                               load: wgpu::LoadOp<wgpu::Color>,
                               pipeline: &wgpu::RenderPipeline,
                               src: &wgpu::BindGroup| {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(pipeline);
            rp.set_bind_group(0, &self.globals_group, &[]);
            rp.set_bind_group(1, src, &[]);
            rp.draw(0..3, 0..1);
        };
        let clear = wgpu::LoadOp::Clear(wgpu::Color::BLACK);
        fullscreen_pass(encoder, "bloom_prefilter", &t.bloom_views[0], clear, &self.p_prefilter, &t.hdr_group);
        // The preset / budget scaler may use a shorter chain (cheaper on weak GPUs).
        let levels = self.bloom_levels;
        for i in 1..levels {
            fullscreen_pass(encoder, "bloom_down", &t.bloom_views[i], clear, &self.p_down, &t.mip_groups[i - 1]);
        }
        for i in (0..levels - 1).rev() {
            fullscreen_pass(encoder, "bloom_up", &t.bloom_views[i], wgpu::LoadOp::Load, &self.p_up, &t.mip_groups[i + 1]);
        }
        draws += (levels * 2 - 1) as u32;
        let _ = &t.bloom_sizes;

        // ---- Composite + overlay into the output.
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: self.timer.as_ref().map(|t| wgpu::RenderPassTimestampWrites {
                    query_set: &t.set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: Some(1),
                }),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_bind_group(0, &self.globals_group, &[]);
            rp.set_pipeline(&self.p_composite);
            rp.set_bind_group(1, &t.composite_group, &[]);
            rp.draw(0..3, 0..1);
            draws += 1;
            if np > 0 {
                rp.set_pipeline(&self.p_player_ldr);
                rp.set_vertex_buffer(0, self.player_buf.slice(..np as u64 * PLAYER_STRIDE));
                rp.draw(0..6, 0..np as u32);
                draws += 1;
                draws += self.avatar.draw_world(&mut rp);
            }
            draws += self.extras.draw_ui(&mut rp);
            draws += self.avatar.draw_ui(&mut rp);
            if nt > 0 {
                rp.set_pipeline(&self.p_text);
                rp.set_bind_group(1, &self.font_group, &[]);
                rp.set_vertex_buffer(0, self.text_buf.slice(..nt as u64 * GLYPH_STRIDE));
                rp.draw(0..6, 0..nt as u32);
                draws += 1;
            }
        }
        if let Some(timer) = self.timer.as_mut() {
            timer.resolve(encoder);
        }
        self.have_frame = true;
        self.last_players = np;
        self.stats = RenderStats { projectiles: n as u32, flashes: nf as u32, draw_calls: draws, upload_bytes: upload };
    }

    /// Screen-density factor in (0, 1]: 1 when sparse, shrinking as the arena
    /// fills. Drives halo size/brightness so chaos stays readable (and cheap).
    pub fn density(n: usize) -> f32 {
        (2500.0 / n.max(1) as f32).sqrt().clamp(0.12, 1.0)
    }

    /// Pixels -> world units (mouse aiming).
    pub fn screen_to_world(&self, world: &World, px: Vec2) -> Vec2 {
        let (v, _) = self.camera(world);
        let clip = Vec2::new(px.x / self.targets.width as f32 * 2.0 - 1.0, 1.0 - px.y / self.targets.height as f32 * 2.0);
        Vec2::new((clip.x - v[2]) / v[0], (clip.y - v[3]) / v[1])
    }

    /// World units -> pixels (for placing UI over world positions).
    pub fn world_to_screen(&self, world: &World, p: Vec2) -> Vec2 {
        // UI anchored to world positions follows the shake; input does not (see `screen_to_world`).
        let (v, _) = self.camera_with(world, self.vfx.camera_fx(world.map.size * 0.5));
        let clip = Vec2::new(p.x * v[0] + v[2], p.y * v[1] + v[3]);
        Vec2::new((clip.x * 0.5 + 0.5) * self.targets.width as f32, (0.5 - clip.y * 0.5) * self.targets.height as f32)
    }
}
