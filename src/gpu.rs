//! One shared wgpu device, and an `Ascii` renderer per wallpaper (plus one for the panel preview).

use crate::atlas::{self, RAMP_LEN};
use crate::look::{self, Look};
use crate::media::{Frame, Player};
use crate::platform;
use crate::store::{Color, Settings};
use bytemuck::{Pod, Zeroable};
use egui_wgpu::wgpu;
use std::time::Instant;

/// Non-sRGB on purpose: the shader works on gamma-encoded colors end to end, as egui expects.
pub const SURFACE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;
pub const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const HALO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const HALO_USAGE: wgpu::TextureUsages = wgpu::TextureUsages::RENDER_ATTACHMENT.union(wgpu::TextureUsages::TEXTURE_BINDING);
const MAX_PROMPT: usize = 256;
const CELL_USAGE: wgpu::TextureUsages = wgpu::TextureUsages::STORAGE_BINDING
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::COPY_DST);

pub struct Gpu {
    pub instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    cells: wgpu::ComputePipeline,
    tone: wgpu::ComputePipeline,
    glow: wgpu::ComputePipeline,
    ascii_surface: wgpu::RenderPipeline,
    ascii_offscreen: wgpu::RenderPipeline,
    /// The CRT glow's light, drawn at half resolution.
    halo: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

impl Gpu {
    #[allow(clippy::new_without_default)] // opens the GPU: not something to do by default
    pub fn new() -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .expect("no GPU adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))
            .expect("no GPU device");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ascii"),
            source: wgpu::ShaderSource::Wgsl(include_str!("ascii.wgsl").into()),
        });
        // `layout: None` lets wgpu derive bind group layouts from the shader.
        let compute = |name| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: None,
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let (cells, tone, glow) = (compute("cells"), compute("tone"), compute("glow"));
        let fullscreen = |fs: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let ascii_surface = fullscreen("fs", SURFACE_FORMAT);
        let ascii_offscreen = fullscreen("fs", OFFSCREEN_FORMAT);
        let halo = fullscreen("halo_fs", HALO_FORMAT);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self { instance, adapter, device, queue, cells, tone, glow, ascii_surface, ascii_offscreen, halo, sampler }
    }

    /// Configure a window surface. `transparent` keeps alpha for the glass panel.
    pub fn configure(
        &self,
        surface: &wgpu::Surface<'_>,
        size: [u32; 2],
        transparent: bool,
    ) -> wgpu::SurfaceConfiguration {
        let caps = surface.get_capabilities(&self.adapter);
        let alpha_mode = if transparent {
            [wgpu::CompositeAlphaMode::PreMultiplied, wgpu::CompositeAlphaMode::PostMultiplied]
                .into_iter()
                .find(|m| caps.alpha_modes.contains(m))
                .unwrap_or(caps.alpha_modes[0])
        } else {
            wgpu::CompositeAlphaMode::Opaque
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: SURFACE_FORMAT,
            width: size[0].max(1),
            height: size[1].max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&self.device, &config);
        config
    }

    /// Next frame of a window surface; reconfigures and skips the frame when it went stale.
    pub fn acquire(
        &self,
        surface: &wgpu::Surface<'_>,
        config: &wgpu::SurfaceConfiguration,
    ) -> Option<wgpu::SurfaceTexture> {
        match surface.get_current_texture() {
            // Reconfiguring while holding `t` would be an error; Outdated comes next frame anyway.
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => Some(t),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surface.configure(&self.device, config);
                None
            }
            _ => None,
        }
    }

    fn ascii(&self, format: wgpu::TextureFormat) -> &wgpu::RenderPipeline {
        if format == OFFSCREEN_FORMAT { &self.ascii_offscreen } else { &self.ascii_surface }
    }

    pub fn texture(
        &self,
        label: &str,
        size: [u32; 2],
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size[0].max(1),
                height: size[1].max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    }

    fn write(&self, texture: &wgpu::Texture, data: &[u8], bytes_per_pixel: u32) {
        self.queue.write_texture(
            texture.as_image_copy(),
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(texture.width() * bytes_per_pixel),
                rows_per_image: Some(texture.height()),
            },
            texture.size(),
        );
    }

    /// Read an RGBA8 texture back to tightly packed bytes (blocks until the GPU is done).
    fn read(&self, texture: &wgpu::Texture) -> Vec<u8> {
        let (w, h) = (texture.width(), texture.height());
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            texture.size(),
        );
        self.queue.submit([enc.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| ());
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let mapped = buffer.slice(..).get_mapped_range().expect("readback map");
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for row in mapped.chunks(padded as usize) {
            out.extend_from_slice(&row[..(w * 4) as usize]);
        }
        out
    }
}

/// Cells that fit in `size` (whole cells only; the leftover margin is centered).
pub fn grid(size: [u32; 2], cell: [u32; 2]) -> [u32; 2] {
    [(size[0] / cell[0]).max(1), (size[1] / cell[1]).max(1)]
}

/// Local contrast under auto tone.
const DETAIL: f32 = 0.6;
/// Auto tone's tint behind glyphs: bright areas read bright without hiding the characters.
const FILL: f32 = 0.12;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct Uniforms {
    surface: [f32; 2],
    cell: [f32; 2],
    grid: [f32; 2],
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    contrast: f32,
    brightness: f32,
    time: f32,
    progress: f32,
    kind: u32,
    seed: u32,
    prompt_len: u32,
    transitioning: u32,
    /// Clockwise quarter turns of the source (rotated video).
    turns: u32,
    /// 1 = CRT glow, scanlines and vignette.
    crt: u32,
    /// Luma levels and midtone gamma that turn a cell's light into glyph density.
    black: f32,
    white: f32,
    gamma: f32,
    /// Local contrast: how much a cell's density is pushed away from its neighborhood's.
    detail: f32,
    /// Bar color (rgb, a unused).
    pad: [f32; 4],
    /// Fade width at the picture's left, top, right and bottom edges (source uv).
    feather: [f32; 4],
    /// One color for every glyph (rgb) if a is 1.
    ink: [f32; 4],
    /// Tint behind each glyph, as a share of its color at full density.
    fill: f32,
    _align: [f32; 3],
}

fn ink(color: Color) -> [f32; 4] {
    let [r, g, b] = match color {
        Color::Picture => return [0.0; 4],
        Color::Green => [60, 255, 110],
        Color::Amber => [255, 176, 0],
        Color::White => [255, 255, 255],
        Color::Accent => platform::accent_color(),
    };
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
}

#[derive(Clone, Copy)]
pub struct Transition {
    /// 0 = decode, 1 = terminal print.
    pub kind: u32,
    pub seed: u32,
    pub progress: f32,
}

pub struct Ascii {
    settings: Settings,
    /// `settings.color` as the shader takes it.
    ink: [f32; 4],
    size: [u32; 2],
    scale: f32,
    cell: [u32; 2],
    grid: [u32; 2],
    atlas: Option<wgpu::Texture>,
    /// Each cell's average color and luma, before toning.
    raw: wgpu::Texture,
    /// rgb = color, a = glyph density.
    cells: wgpu::Texture,
    /// How bright each cell looks on screen, for the CRT bloom.
    glow: wgpu::Texture,
    /// Each cell's glyph and color as drawn, for the CRT halo.
    shown: wgpu::Texture,
    /// The CRT glow's light at half the target size (1 x 1 while the glow is off).
    halo: wgpu::Texture,
    old: wgpu::Texture,
    source: Option<wgpu::Texture>,
    /// `Frame::turns` of `source`.
    turns: u32,
    /// What the analysis found in the current media.
    look: Look,
    glyphs: wgpu::Buffer,
    uniforms: wgpu::Buffer,
    prompt_len: u32,
    cells_dirty: bool,
    born: Instant,
}

impl Ascii {
    pub fn new(gpu: &Gpu, settings: &Settings, size: [u32; 2], scale: f32) -> Result<Self, String> {
        let buffer = |label, size, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let mut me = Self {
            settings: settings.clone(),
            ink: [0.0; 4],
            size,
            scale,
            cell: [1, 1],
            grid: [1, 1],
            atlas: None,
            raw: gpu.texture("raw", [1, 1], wgpu::TextureFormat::Rgba8Unorm, CELL_USAGE),
            cells: gpu.texture("cells", [1, 1], wgpu::TextureFormat::Rgba8Unorm, CELL_USAGE),
            glow: gpu.texture("glow", [1, 1], wgpu::TextureFormat::Rgba8Unorm, CELL_USAGE),
            shown: gpu.texture("shown", [1, 1], wgpu::TextureFormat::Rgba8Unorm, CELL_USAGE),
            halo: gpu.texture("halo", [1, 1], HALO_FORMAT, HALO_USAGE),
            old: gpu.texture("old", [1, 1], wgpu::TextureFormat::Rgba8Unorm, CELL_USAGE),
            source: None,
            turns: 0,
            look: Look::default(),
            glyphs: buffer("glyphs", ((RAMP_LEN + MAX_PROMPT) * 4) as u64, wgpu::BufferUsages::STORAGE),
            uniforms: buffer("uniforms", size_of::<Uniforms>() as u64, wgpu::BufferUsages::UNIFORM),
            prompt_len: 0,
            cells_dirty: true,
            born: Instant::now(),
        };
        me.configure(gpu, settings, size, scale)?;
        Ok(me)
    }

    /// Apply settings / target size; rebuilds only what changed. Keeps the current source.
    pub fn configure(&mut self, gpu: &Gpu, settings: &Settings, size: [u32; 2], scale: f32) -> Result<(), String> {
        let font_changed = self.atlas.is_none()
            || settings.font != self.settings.font
            || settings.font_size != self.settings.font_size
            || scale != self.scale;
        if font_changed {
            let a = atlas::build(&settings.font, (settings.font_size * scale).max(2.0))?;
            let tex = gpu.texture(
                "atlas",
                [a.cell_w * atlas::COUNT, a.cell_h],
                wgpu::TextureFormat::R8Unorm,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            );
            gpu.write(&tex, &a.pixels, 1);
            gpu.queue.write_buffer(&self.glyphs, 0, bytemuck::cast_slice(&a.ramp));
            self.atlas = Some(tex);
            self.cell = [a.cell_w, a.cell_h];
        }
        let grid = grid(size, self.cell);
        if grid != self.grid {
            self.grid = grid;
            self.raw = gpu.texture("raw", grid, wgpu::TextureFormat::Rgba8Unorm, CELL_USAGE);
            self.cells = gpu.texture("cells", grid, wgpu::TextureFormat::Rgba8Unorm, CELL_USAGE);
            self.glow = gpu.texture("glow", grid, wgpu::TextureFormat::Rgba8Unorm, CELL_USAGE);
            self.shown = gpu.texture("shown", grid, wgpu::TextureFormat::Rgba8Unorm, CELL_USAGE);
        }
        let halo = if settings.crt { [size[0].div_ceil(2), size[1].div_ceil(2)] } else { [1, 1] };
        if [self.halo.width(), self.halo.height()] != halo {
            self.halo = gpu.texture("halo", halo, HALO_FORMAT, HALO_USAGE);
        }
        self.settings = settings.clone();
        self.ink = ink(settings.color);
        self.size = size;
        self.scale = scale;
        self.cells_dirty = true;
        Ok(())
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn resize(&mut self, gpu: &Gpu, size: [u32; 2], scale: f32) -> Result<(), String> {
        let settings = self.settings.clone();
        self.configure(gpu, &settings, size, scale)
    }

    fn source_texture(gpu: &Gpu, frame: &Frame, reuse: Option<&wgpu::Texture>) -> wgpu::Texture {
        let format = if frame.bgra {
            wgpu::TextureFormat::Bgra8Unorm
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let tex = match reuse {
            Some(t) if t.width() == frame.width && t.height() == frame.height && t.format() == format => t.clone(),
            _ => gpu.texture(
                "source",
                [frame.width, frame.height],
                format,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            ),
        };
        gpu.write(&tex, &frame.data, 4);
        tex
    }

    /// The longest side, in source pixels, a `src`-sized picture needs for every cell to
    /// still get its 4 x 4 samples at the current framing. Decoding video bigger is waste.
    pub fn side_needed(&self, src: [u32; 2], turns: u8, look: &Look) -> u32 {
        let upright = if turns % 2 == 1 { [src[1], src[0]] } else { src };
        let view = look::view(look, upright, self.size, self.settings.shape);
        let (w, h) = (upright[0].max(1) as f32, upright[1].max(1) as f32);
        // The screen spans `scale` of the picture, over `grid` cells of 4 samples each.
        let k = (4.0 * self.grid[0] as f32 / (view.scale[0] * w)).max(4.0 * self.grid[1] as f32 / (view.scale[1] * h));
        (k * w.max(h)).ceil() as u32
    }

    /// Decode `player`'s video only as big as these cells need (after the media, the
    /// settings or the size changed).
    pub fn fit(&self, player: &mut Player) {
        let f = player.current();
        let side = self.side_needed([f.width, f.height], f.turns, &player.look);
        player.fit_video(side);
    }

    /// Frame and tone by this analysis from now on (call when the media changes).
    pub fn set_look(&mut self, look: Look) {
        self.look = look;
        self.cells_dirty = true;
    }

    pub fn upload(&mut self, gpu: &Gpu, frame: &Frame) {
        self.source = Some(Self::source_texture(gpu, frame, self.source.as_ref()));
        self.turns = frame.turns.into();
        self.cells_dirty = true;
    }

    /// Freeze what's on screen now as the transition's starting picture.
    pub fn snapshot_old(&mut self, gpu: &Gpu) {
        self.old = gpu.texture("old", self.grid, wgpu::TextureFormat::Rgba8Unorm, CELL_USAGE);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_texture(self.cells.as_image_copy(), self.old.as_image_copy(), self.cells.size());
        gpu.queue.submit([enc.finish()]);
    }

    /// Use an arbitrary picture (e.g. the macOS wallpaper) as the transition's starting point.
    pub fn old_from_frame(&mut self, gpu: &Gpu, frame: &Frame) {
        let src = Self::source_texture(gpu, frame, None);
        self.old = gpu.texture("old", self.grid, wgpu::TextureFormat::Rgba8Unorm, CELL_USAGE);
        let look = look::analyze(frame);
        let mut u = self.uniforms_for([frame.width, frame.height], frame.turns.into(), &look, None);
        u.ink = [0.0; 4]; // it starts in its own colors
        gpu.queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        self.encode_cells(gpu, &mut enc, &src, &self.old);
        gpu.queue.submit([enc.finish()]);
    }

    pub fn set_prompt(&mut self, gpu: &Gpu, text: &str) {
        let idx: Vec<u32> = text
            .chars()
            .take(MAX_PROMPT)
            .map(|c| if (' '..='~').contains(&c) { c as u32 - 32 } else { '?' as u32 - 32 })
            .collect();
        self.prompt_len = idx.len() as u32;
        if !idx.is_empty() {
            gpu.queue.write_buffer(&self.glyphs, (RAMP_LEN * 4) as u64, bytemuck::cast_slice(&idx));
        }
    }

    fn uniforms_for(&self, src: [u32; 2], turns: u32, look: &Look, t: Option<Transition>) -> Uniforms {
        // Frame by the upright shape: a quarter turn swaps width and height.
        let upright = if turns % 2 == 1 { [src[1], src[0]] } else { src };
        let view = look::view(look, upright, self.size, self.settings.shape);
        let auto = self.settings.auto;
        Uniforms {
            surface: [self.size[0] as f32, self.size[1] as f32],
            cell: [self.cell[0] as f32, self.cell[1] as f32],
            grid: [self.grid[0] as f32, self.grid[1] as f32],
            uv_scale: view.scale,
            uv_offset: view.offset,
            contrast: self.settings.contrast,
            brightness: self.settings.brightness,
            // Wrapped: an f32 of seconds since launch gets too coarse for 20 Hz after ~6 days.
            time: (self.born.elapsed().as_secs_f64() % 3600.0) as f32,
            progress: t.map_or(1.0, |t| t.progress),
            kind: t.map_or(0, |t| t.kind),
            seed: t.map_or(0, |t| t.seed),
            prompt_len: self.prompt_len,
            transitioning: t.is_some() as u32,
            turns,
            crt: self.settings.crt as u32,
            black: if auto { look.black } else { 0.0 },
            white: if auto { look.white } else { 1.0 },
            gamma: if auto { look.gamma } else { 1.0 },
            detail: if auto { DETAIL } else { 0.0 },
            pad: [look.pad[0], look.pad[1], look.pad[2], 0.0],
            feather: view.feather,
            ink: self.ink,
            fill: if auto { FILL } else { 0.0 },
            _align: [0.0; 3],
        }
    }

    /// Average the source under each cell into `raw`, then tone that into `out`.
    fn encode_cells(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, src: &wgpu::Texture, out: &wgpu::Texture) {
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let (src, raw, out) = (view(src), view(&self.raw), view(out));
        let cells = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cells"),
            layout: &gpu.cells.get_bind_group_layout(0),
            entries: &[
                entry(0, self.uniforms.as_entire_binding()),
                entry(1, wgpu::BindingResource::TextureView(&src)),
                entry(2, wgpu::BindingResource::Sampler(&gpu.sampler)),
                entry(3, wgpu::BindingResource::TextureView(&raw)),
            ],
        });
        let tone = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tone"),
            layout: &gpu.tone.get_bind_group_layout(0),
            entries: &[
                entry(0, self.uniforms.as_entire_binding()),
                entry(12, wgpu::BindingResource::TextureView(&raw)),
                entry(13, wgpu::BindingResource::TextureView(&out)),
            ],
        });
        let mut pass = enc.begin_compute_pass(&Default::default());
        let groups = (self.grid[0].div_ceil(8), self.grid[1].div_ceil(8));
        for (pipeline, bind) in [(&gpu.cells, &cells), (&gpu.tone, &tone)] {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.dispatch_workgroups(groups.0, groups.1, 1);
        }
    }

    pub fn render(&mut self, gpu: &Gpu, target: &wgpu::TextureView, format: wgpu::TextureFormat, t: Option<Transition>) {
        let src_size = self.source.as_ref().map_or([1, 1], |s| [s.width(), s.height()]);
        gpu.queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&self.uniforms_for(src_size, self.turns, &self.look, t)));
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        if std::mem::take(&mut self.cells_dirty)
            && let Some(src) = &self.source
        {
            self.encode_cells(gpu, &mut enc, src, &self.cells);
        }
        let pipeline = gpu.ascii(format);
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let (cells, old, atlas) = (view(&self.cells), view(&self.old), view(self.atlas.as_ref().unwrap()));
        let (glow, shown) = (view(&self.glow), view(&self.shown));
        if self.settings.crt {
            let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("glow"),
                layout: &gpu.glow.get_bind_group_layout(0),
                entries: &[
                    entry(0, self.uniforms.as_entire_binding()),
                    entry(4, wgpu::BindingResource::TextureView(&cells)),
                    entry(5, wgpu::BindingResource::TextureView(&old)),
                    entry(6, wgpu::BindingResource::TextureView(&atlas)),
                    entry(7, self.glyphs.as_entire_binding()),
                    entry(8, wgpu::BindingResource::TextureView(&glow)),
                    entry(10, wgpu::BindingResource::TextureView(&shown)),
                ],
            });
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&gpu.glow);
                pass.set_bind_group(0, &bind, &[]);
                pass.dispatch_workgroups(self.grid[0].div_ceil(8), self.grid[1].div_ceil(8), 1);
            }
            let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("halo"),
                layout: &gpu.halo.get_bind_group_layout(0),
                entries: &[
                    entry(0, self.uniforms.as_entire_binding()),
                    entry(2, wgpu::BindingResource::Sampler(&gpu.sampler)),
                    entry(6, wgpu::BindingResource::TextureView(&atlas)),
                    entry(9, wgpu::BindingResource::TextureView(&glow)),
                    entry(11, wgpu::BindingResource::TextureView(&shown)),
                ],
            });
            let halo = view(&self.halo);
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("halo"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &halo,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&gpu.halo);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        let halo = view(&self.halo);
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ascii"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                entry(0, self.uniforms.as_entire_binding()),
                entry(4, wgpu::BindingResource::TextureView(&cells)),
                entry(5, wgpu::BindingResource::TextureView(&old)),
                entry(6, wgpu::BindingResource::TextureView(&atlas)),
                entry(7, self.glyphs.as_entire_binding()),
                entry(2, wgpu::BindingResource::Sampler(&gpu.sampler)),
                entry(14, wgpu::BindingResource::TextureView(&halo)),
            ],
        });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ascii"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit([enc.finish()]);
    }

    /// The finished image at full size, RGBA8 (for the real wallpaper still).
    pub fn export(&mut self, gpu: &Gpu) -> Vec<u8> {
        let tex = gpu.texture(
            "still",
            self.size,
            OFFSCREEN_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        self.render(gpu, &tex.create_view(&Default::default()), OFFSCREEN_FORMAT, None);
        gpu.read(&tex)
    }
}

fn entry(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::Shape;

    #[test]
    fn grid_math() {
        // MacBook Air 13" @2x with 12x24 px cells: whole cells only.
        assert_eq!(grid([2560, 1664], [12, 24]), [213, 69]);
        assert_eq!(grid([5, 5], [12, 24]), [1, 1]);
    }

    #[test]
    fn video_decodes_only_as_big_as_the_framing_needs() {
        let gpu = Gpu::new();
        let ascii = Ascii::new(&gpu, &Settings::default(), [1280, 720], 1.0).unwrap();
        let rows = ascii.grid[1];
        // A portrait clip shown at full height needs 4 samples per cell each way (cells are
        // narrow, so across is what binds): far below the 1280 px it decoded at before.
        let side = ascii.side_needed([720, 1280], 0, &Look::default());
        assert!(side >= 4 * rows && side < 520, "{side} for {rows} rows");
        // Stored sideways with a quarter turn: same answer.
        assert_eq!(ascii.side_needed([1280, 720], 1, &Look::default()), side);
        // A landscape clip filling the screen needs 4 px per column.
        let cols = ascii.grid[0];
        let wide = ascii.side_needed([1920, 1080], 0, &Look::default());
        assert!(wide >= 4 * cols && wide < 4 * cols + 8, "{wide} for {cols} cols");
    }

    #[test]
    fn renders_a_photo_to_ascii() {
        let gpu = Gpu::new();
        let settings = Settings::default();
        let mut ascii = Ascii::new(&gpu, &settings, [320, 200], 1.0).unwrap();
        // Left half black, right half red.
        let (w, h) = (64u32, 64u32);
        let data = (0..w * h).flat_map(|i| if i % w < w / 2 { [0, 0, 0, 255] } else { [255, 0, 0, 255] }).collect();
        ascii.upload(&gpu, &Frame { width: w, height: h, bgra: false, turns: 0, data, time: 0.0 });
        let out = ascii.export(&gpu);
        let px = |x: u32, y: u32| &out[((y * 320 + x) * 4) as usize..][..3];
        let (left_ink, right_red): (u32, u32) = (0..200).fold((0, 0), |(l, r), y| {
            let left = (10..150).map(|x| px(x, y).iter().map(|&c| c as u32).sum::<u32>()).sum::<u32>();
            let right = (170..310).filter(|&x| px(x, y)[0] > 128 && px(x, y)[1] < 40).count() as u32;
            (l + left, r + right)
        });
        assert_eq!(left_ink, 0, "black source = blank cells");
        assert!(right_red > 500, "red source = red glyphs, got {right_red} red px");
    }

    #[test]
    fn a_color_theme_replaces_every_hue_and_keeps_the_density() {
        let gpu = Gpu::new();
        let render = |color| {
            let mut ascii = Ascii::new(&gpu, &Settings { color, ..Settings::default() }, [320, 200], 1.0).unwrap();
            // Red to blue across, black at the bottom.
            let data = (0..64 * 64u32).flat_map(|i| if i / 64 > 40 { [0, 0, 0, 255] } else { [255 - i as u8 % 64 * 4, 0, i as u8 % 64 * 4, 255] }).collect();
            ascii.upload(&gpu, &Frame { width: 64, height: 64, bgra: false, turns: 0, data, time: 0.0 });
            let out = ascii.export(&gpu);
            // Compare densities, not dark pixels: GPUs may round those either way.
            let density: Vec<u8> = gpu.read(&ascii.cells).chunks(4).map(|c| c[3]).collect();
            (out, density)
        };
        let ((picture, glyphs), (amber, amber_glyphs)) = (render(Color::Picture), render(Color::Amber));
        assert_eq!(glyphs, amber_glyphs, "same glyphs");
        assert!(amber.chunks(4).filter(|p| p[0] > 100).count() > 1000);
        assert!(amber.chunks(4).all(|p| p[2] == 0 && p[0] >= p[1]), "all amber");
        assert!(picture.chunks(4).any(|p| p[2] > 100), "the picture's own blue");
    }

    #[test]
    fn quarter_turn_rotates_the_source_clockwise() {
        let gpu = Gpu::new();
        let mut ascii = Ascii::new(&gpu, &Settings::default(), [320, 200], 1.0).unwrap();
        // Stored sideways: left half red. One clockwise turn puts that half on top.
        let (w, h) = (64u32, 64u32);
        let data = (0..w * h).flat_map(|i| if i % w < w / 2 { [255, 0, 0, 255] } else { [0, 0, 0, 255] }).collect();
        ascii.upload(&gpu, &Frame { width: w, height: h, bgra: false, turns: 1, data, time: 0.0 });
        let out = ascii.export(&gpu);
        let red_rows = |rows: std::ops::Range<u32>| {
            rows.flat_map(|y| (0..320).map(move |x| (x, y))).filter(|&(x, y)| out[((y * 320 + x) * 4) as usize] > 128).count()
        };
        assert!(red_rows(10..90) > 500, "top half shows the red side");
        assert_eq!(red_rows(110..200), 0, "bottom half shows the black side");
    }

    #[test]
    fn print_transition_keeps_the_prompt_line_black() {
        let gpu = Gpu::new();
        let (w, h) = (320u32, 200u32);
        // A bright picture: auto tone tints dense cells, which the prompt line must not get.
        let mut ascii = Ascii::new(&gpu, &Settings::default(), [w, h], 1.0).unwrap();
        ascii.upload(&gpu, &Frame { width: 8, height: 8, bgra: false, turns: 0, data: vec![240; 8 * 8 * 4], time: 0.0 });
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let tex = gpu.texture("t", [w, h], OFFSCREEN_FORMAT, usage);
        // Typing the (empty) prompt: nothing is printed yet, so only the cursor may light up.
        let typing = Transition { kind: 1, seed: 1, progress: 0.25 };
        ascii.render(&gpu, &tex.create_view(&Default::default()), OFFSCREEN_FORMAT, Some(typing));
        let out = gpu.read(&tex);
        let past_cursor = 3 * ascii.cell[0]; // the cursor blinks in column 0
        let lit = (0..h).flat_map(|y| (past_cursor..w).map(move |x| (x, y)));
        assert_eq!(lit.filter(|&(x, y)| out[((y * w + x) * 4) as usize..][..3].iter().any(|&c| c > 0)).count(), 0);
    }

    #[test]
    fn crt_glow_fills_gaps_around_glyphs_and_leaves_black_black() {
        let gpu = Gpu::new();
        let size = [320, 200];
        // Left half black, right half white.
        let (w, h) = (64u32, 64u32);
        let data: Vec<u8> = (0..w * h).flat_map(|i| if i % w < w / 2 { [0, 0, 0, 255] } else { [255, 255, 255, 255] }).collect();
        let render = |crt: bool| {
            let mut ascii = Ascii::new(&gpu, &Settings { crt, shape: Shape::Fill, auto: false, ..Settings::default() }, size, 1.0).unwrap();
            ascii.upload(&gpu, &Frame { width: w, height: h, bgra: false, turns: 0, data: data.clone(), time: 0.0 });
            ascii.export(&gpu)
        };
        // Pixels darker than `v` in a column band, away from the black margin around the grid.
        let dark = |out: &[u8], xs: std::ops::Range<u32>, v: u8| {
            (20..180).flat_map(|y| xs.clone().map(move |x| (x, y))).filter(|&(x, y)| out[((y * 320 + x) * 4) as usize] < v).count()
        };
        let (off, on) = (render(false), render(true));
        let (gaps_off, gaps_on) = (dark(&off, 200..300, 30), dark(&on, 200..300, 30));
        assert!(gaps_off > 2000, "without glow, white glyphs have black gaps: {gaps_off}");
        assert!(gaps_on * 4 < gaps_off, "glow fills most of them: {gaps_on} vs {gaps_off}");
        assert_eq!(dark(&on, 20..120, 1), 100 * 160, "black stays black away from the glyphs");
    }
}
