use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE,
    D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CULL_NONE, D3D11_FILL_SOLID,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAP_READ, D3D11_RASTERIZER_DESC,
    D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::Mode;

mod shaders {
    include!("shaders.rs");
}

#[repr(C)]
#[derive(Clone, Copy)]
struct StudioShape {
    corner_horizontal: [f32; 4],
    corner_vertical: [f32; 4],
    contour_info: [f32; 4],
    contour_points: [[f32; 4]; 128],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ControlConstants {
    glass: [f32; 4],
    tint: [f32; 4],
    blur: [f32; 4],
    glare: [f32; 4],
    glare2: [f32; 4],
    edge: [f32; 4],
    edge2: [f32; 4],
    shadow: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GlassConstants {
    surface_origin: [f32; 2],
    surface_size: [f32; 2],
    output_origin: [f32; 2],
    output_size: [f32; 2],
    lens_origin: [f32; 2],
    lens_size: [f32; 2],
    effect: [f32; 4],
    sample_bounds_min: [f32; 2],
    sample_bounds_max: [f32; 2],
    interaction: [f32; 4],
    motion: [f32; 4],
    readability: [f32; 4],
    optical: [f32; 4],
    studio: StudioShape,
    controls: ControlConstants,
}

const _: [(); 2096] = [(); size_of::<StudioShape>()];
const _: [(); 2368] = [(); size_of::<GlassConstants>()];

// Adapted from studio-shape.h's MIT-licensed smooth-corner and contour
// geometry, from iyinchao/liquid-glass-studio. Original copyright:
// Copyright (c) 2024 Charles Yin. See ../LICENSE-MIT-liquid-glass-studio.txt.
#[derive(Clone, Copy)]
struct Geometry {
    width: f64,
    height: f64,
    radius: f64,
    smoothing: f64,
}

type Transition = [f64; 4];

fn make_transition(angle: f64) -> Transition {
    if angle < 0.0001 {
        return [0.0; 4];
    }
    let sine = angle.sin();
    let half = (angle / 2.0).sin();
    let d = 2.0 * half * half;
    let c = d / angle.tan();
    let b = 3.0 * d * d / (2.0 * sine * sine * sine);
    [b, c, d, 3.0 * b + c - sine]
}

fn fit_transition(smoothing: f64, available: f64) -> Transition {
    let mut low = 0.0;
    let mut high = smoothing.clamp(0.0, 1.0) * std::f64::consts::PI / 4.0;
    if make_transition(high)[3] <= available {
        return make_transition(high);
    }
    for _ in 0..32 {
        let mid = (low + high) / 2.0;
        if make_transition(mid)[3] > available {
            high = mid;
        } else {
            low = mid;
        }
    }
    make_transition(low)
}

fn smooth_quarter(g: Geometry) -> Vec<(f64, f64)> {
    let radius = g.radius.max(0.0).min((g.width / 2.0).min(g.height / 2.0));
    let w = g.width / 2.0;
    let h = g.height / 2.0;
    if radius == 0.0 {
        return vec![(w, 0.0), (w, h), (0.0, h)];
    }
    let horizontal = fit_transition(g.smoothing, (g.width / 2.0 / radius - 1.0).max(0.0));
    let vertical = fit_transition(g.smoothing, (g.height / 2.0 / radius - 1.0).max(0.0));
    let transition_point = |t: f64, k: Transition| {
        let cube = t * t * t;
        (k[0] * (6.0 * t - 3.0 * t * t) + k[1] * cube, k[2] * cube)
    };
    let mut points = Vec::with_capacity(200);
    points.push((w, 0.0));
    points.push((w, (h - radius * (1.0 + vertical[3])).max(0.0)));
    if vertical[2] > 0.0 {
        for i in 1..=64 {
            let p = transition_point(i as f64 / 64.0, vertical);
            points.push((
                w - radius * p.1,
                h - radius * (1.0 + vertical[3]) + radius * p.0,
            ));
        }
    }
    let from = if vertical[2] > 0.0 {
        vertical[2].atan2(vertical[1])
    } else {
        0.0
    };
    let to = std::f64::consts::PI / 2.0
        - if horizontal[2] > 0.0 {
            horizontal[2].atan2(horizontal[1])
        } else {
            0.0
        };
    for i in 0..=64 {
        let angle = from + (to - from) * i as f64 / 64.0;
        points.push((
            w - radius + radius * angle.cos(),
            h - radius + radius * angle.sin(),
        ));
    }
    if horizontal[2] > 0.0 {
        for i in (0..64).rev() {
            let p = transition_point(i as f64 / 64.0, horizontal);
            points.push((
                w - radius * (1.0 + horizontal[3]) + radius * p.0,
                h - radius * p.1,
            ));
        }
    }
    points.push((0.0, h));
    points
}

fn build_studio_shape(lens_width: f32, lens_height: f32, radius: f32, dpi: f32) -> StudioShape {
    let mut result = StudioShape {
        corner_horizontal: [0.0; 4],
        corner_vertical: [0.0; 4],
        contour_info: [0.0; 4],
        contour_points: [[0.0; 4]; 128],
    };
    if !(dpi > 0.0 && lens_width > 0.0 && lens_height > 0.0) {
        return result;
    }
    let geometry = Geometry {
        width: lens_width as f64 / dpi as f64,
        height: lens_height as f64 / dpi as f64,
        radius: radius as f64 / dpi as f64,
        smoothing: 1.0,
    };
    let clamped_radius = geometry
        .radius
        .max(0.0)
        .min((geometry.width / 2.0).min(geometry.height / 2.0));
    let horizontal = fit_transition(
        geometry.smoothing,
        if clamped_radius > 0.0 {
            (geometry.width / 2.0 / clamped_radius - 1.0).max(0.0)
        } else {
            0.0
        },
    );
    let vertical = fit_transition(
        geometry.smoothing,
        if clamped_radius > 0.0 {
            (geometry.height / 2.0 / clamped_radius - 1.0).max(0.0)
        } else {
            0.0
        },
    );
    result.corner_horizontal = horizontal.map(|v| v as f32);
    result.corner_vertical = vertical.map(|v| v as f32);
    let quarter = smooth_quarter(geometry);
    let mut samples = vec![(geometry.width / 2.0, 0.0, 0.0f64)];
    for &(x, y) in &quarter {
        let &(px, py, length) = samples.last().unwrap();
        let distance = ((x - px).powi(2) + (y - py).powi(2)).sqrt();
        if distance > 0.000001 {
            samples.push((x, y, length + distance));
        }
    }
    let quarter_length = samples.last().unwrap().2;
    if samples.len() < 2 || !(quarter_length > 0.0) {
        return result;
    }
    #[derive(Clone, Copy)]
    struct Piece {
        a: usize,
        b: usize,
        split: usize,
        error: f64,
    }
    let fit = |a: usize, b: usize| {
        let (sx, sy, sl) = samples[a];
        let (ex, ey, el) = samples[b];
        let mut piece = Piece {
            a,
            b,
            split: a,
            error: 0.0,
        };
        for i in a + 1..b {
            let (x, y, length) = samples[i];
            let t = (length - sl) / (el - sl);
            let deviation =
                ((x - sx - (ex - sx) * t).powi(2) + (y - sy - (ey - sy) * t).powi(2)).sqrt();
            if deviation > piece.error {
                piece = Piece {
                    a,
                    b,
                    split: i,
                    error: deviation,
                };
            }
        }
        piece
    };
    let mut pieces = vec![fit(0, samples.len() - 1)];
    while pieces.len() < 32 {
        let mut worst: Option<usize> = None;
        for (i, piece) in pieces.iter().enumerate() {
            if piece.error > 0.1 && worst.map_or(true, |j| piece.error > pieces[j].error) {
                worst = Some(i);
            }
        }
        let Some(index) = worst else { break };
        let piece = pieces[index];
        pieces[index] = fit(piece.a, piece.split);
        pieces.insert(index + 1, fit(piece.split, piece.b));
    }
    let mut quarter_samples = Vec::with_capacity(pieces.len() + 1);
    for piece in &pieces {
        quarter_samples.push(samples[piece.a]);
    }
    quarter_samples.push(*samples.last().unwrap());

    let segment_count = quarter_samples.len() - 1;
    let mut count = 0usize;
    let mut write = |x: f64, y: f64, length: f64| {
        let point = &mut result.contour_points[count];
        point[0] = x as f32;
        point[1] = y as f32;
        point[2] = (length / (4.0 * quarter_length)) as f32;
        point[3] = (1.0 / quarter_length) as f32;
        count += 1;
    };
    for i in 0..segment_count {
        let (x, y, length) = quarter_samples[i];
        write(x, y, length);
    }
    for i in (1..=segment_count).rev() {
        let (x, y, length) = quarter_samples[i];
        write(-x, y, 2.0 * quarter_length - length);
    }
    for i in 0..segment_count {
        let (x, y, length) = quarter_samples[i];
        write(-x, -y, 2.0 * quarter_length + length);
    }
    for i in (1..=segment_count).rev() {
        let (x, y, length) = quarter_samples[i];
        write(x, -y, 4.0 * quarter_length - length);
    }
    result.contour_info[0] = count as f32;
    result.contour_info[1] = radius;
    result
}

fn default_controls() -> ControlConstants {
    let controls = ControlConstants {
        glass: [20.0, 1.4, 0.05, 7.0],
        tint: [1.0, 1.0, 1.0, 0.0],
        blur: [1.0, 1.0, 90.0, 30.0],
        glare: [0.0, 0.90, 30.0, 0.20],
        glare2: [0.50, 0.80, 0.20, 30.0],
        edge: [0.20, 0.30, 1.0, 0.75],
        edge2: [0.67, 0.0, 0.25, 0.0],
        shadow: [0.15, 25.0, 0.0, 10.0],
    };
    controls
}

fn empty_studio_shape() -> StudioShape {
    StudioShape {
        corner_horizontal: [0.0; 4],
        corner_vertical: [0.0; 4],
        contour_info: [0.0; 4],
        contour_points: [[0.0; 4]; 128],
    }
}

fn render_solid_overlay(wh: [usize; 2], bounds: [i32; 4], dpi: u32) -> Vec<u32> {
    let [w, h] = wh;
    let mut out = vec![0u32; w * h];
    let scale = dpi as f32 / 96.0;
    let l = bounds[0] as f32;
    let t = bounds[1] as f32;
    let r = bounds[2] as f32;
    let b = bounds[3] as f32;
    let half_w = (r - l) * 0.5;
    let half_h = (b - t) * 0.5;
    if half_w <= 0.0 || half_h <= 0.0 {
        return out;
    }
    let cx = (l + r) * 0.5;
    let cy = (t + b) * 0.5;
    let radius = (34.0 * scale).min(half_w).min(half_h);
    let inner_x = (half_w - radius).max(0.0);
    let inner_y = (half_h - radius).max(0.0);
    let shadow_spread = (14.0 * scale).ceil() as i32;
    let shadow_dy = 4.0 * scale;
    let y0 = (bounds[1] - shadow_spread).max(0) as usize;
    let y1 = (bounds[3] + shadow_spread + shadow_dy.ceil() as i32).min(h as i32).max(0) as usize;
    let x0 = (bounds[0] - shadow_spread).max(0) as usize;
    let x1 = (bounds[2] + shadow_spread).min(w as i32).max(0) as usize;
    let rim_width = (1.15 * scale).max(1.0);
    // Rich solid slate panel surface matching HarborDesk .42 Solid / GlassBoard dark surface.
    let base_r = 36.0f32;
    let base_g = 42.0f32;
    let base_b = 54.0f32;
    let base_a = 0.94f32;
    for y in y0..y1 {
        let py = y as f32 + 0.5;
        let row_off = y * w;
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            let qx = (px - cx).abs() - inner_x;
            let qy = (py - cy).abs() - inner_y;
            let sd = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
            let body_cov = (0.5 - sd).clamp(0.0, 1.0);
            let sqx = (px - cx).abs() - inner_x;
            let sqy = (py - (cy + shadow_dy)).abs() - inner_y;
            let ssd = sqx.max(0.0).hypot(sqy.max(0.0)) + sqx.max(sqy).min(0.0) - radius;
            let shadow_a = if ssd < shadow_spread as f32 {
                let norm = (ssd.max(0.0) / shadow_spread as f32).clamp(0.0, 1.0);
                let smooth = 1.0 - norm * norm * (3.0 - 2.0 * norm);
                0.24 * smooth
            } else {
                0.0
            };
            if body_cov <= 0.0 && shadow_a <= 0.0 {
                continue;
            }
            let rim = if sd <= 0.0 && sd >= -rim_width {
                let edge_t = 1.0 - (-sd / rim_width).clamp(0.0, 1.0);
                let top_bias = if py < cy { 0.22 } else { 0.11 };
                top_bias * edge_t
            } else {
                0.0
            };
            let fg_a = body_cov * base_a;
            let fg_r = (base_r * (1.0 - rim) + 255.0 * rim) * fg_a;
            let fg_g = (base_g * (1.0 - rim) + 255.0 * rim) * fg_a;
            let fg_b = (base_b * (1.0 - rim) + 255.0 * rim) * fg_a;
            let out_a = fg_a + shadow_a * (1.0 - fg_a);
            let out_r = fg_r.clamp(0.0, 255.0).round() as u8;
            let out_g = fg_g.clamp(0.0, 255.0).round() as u8;
            let out_b = fg_b.clamp(0.0, 255.0).round() as u8;
            let out_alpha = (out_a * 255.0).clamp(0.0, 255.0).round() as u8;
            out[row_off + x] = u32::from_le_bytes([out_b, out_g, out_r, out_alpha]);
        }
    }
    out
}

fn constants(
    wh: [usize; 2],
    bounds: [i32; 4],
    dpi: u32,
    mode: Mode,
    studio: StudioShape,
) -> GlassConstants {
    let scale = dpi as f32 / 96.0;
    let lens_width = (bounds[2] - bounds[0]) as f32;
    let lens_height = (bounds[3] - bounds[1]) as f32;
    let radius = 34.0 * scale;
    let mut value = GlassConstants {
        surface_origin: [0.0, 0.0],
        surface_size: [wh[0] as f32, wh[1] as f32],
        output_origin: [0.0, 0.0],
        output_size: [wh[0] as f32, wh[1] as f32],
        lens_origin: [bounds[0] as f32, bounds[1] as f32],
        lens_size: [lens_width, lens_height],
        effect: [0.69, 0.18, 1.10, scale],
        sample_bounds_min: [0.0, 0.0],
        sample_bounds_max: [(wh[0] - 1) as f32, (wh[1] - 1) as f32],
        interaction: [0.0; 4],
        motion: [0.0; 4],
        readability: [0.0, 1.0, 0.0, 0.0],
        optical: [0.0, 3.0, 0.55, radius],
        studio,
        controls: default_controls(),
    };
    if mode == Mode::Frosted {
        value.effect[0] = -1.0;
        value.effect[2] = -radius;
        value.motion = [0.70, 0.60, 0.50, 1.0];
        value.studio = empty_studio_shape();
    }
    value
}

pub(crate) struct Renderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vertex: ID3D11VertexShader,
    liquid: ID3D11PixelShader,
    frosted: ID3D11PixelShader,
    constants: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    rasterizer: ID3D11RasterizerState,
    size: Option<[usize; 2]>,
    source: Option<ID3D11Texture2D>,
    source_view: Option<ID3D11ShaderResourceView>,
    output: Option<ID3D11Texture2D>,
    target: Option<ID3D11RenderTargetView>,
    staging: Option<ID3D11Texture2D>,
    studio_cache: RefCell<Vec<([u32; 4], StudioShape)>>,
}

impl Renderer {
    pub(crate) fn new() -> Result<Self, String> {
        match Self::with_driver(D3D_DRIVER_TYPE_HARDWARE) {
            Ok(renderer) => Ok(renderer),
            Err(hardware_error) => Self::with_driver(D3D_DRIVER_TYPE_WARP).map_err(|warp_error| {
                format!("create D3D11 hardware failed ({hardware_error}); WARP fallback failed ({warp_error})")
            }),
        }
    }

    #[cfg(test)]
    pub(crate) fn new_warp() -> Result<Self, String> {
        Self::with_driver(D3D_DRIVER_TYPE_WARP)
    }

    fn with_driver(driver: D3D_DRIVER_TYPE) -> Result<Self, String> {
        let (device, context) = create_device(driver)?;
        let vertex = unsafe { create_vertex(&device, shaders::VERTEX) }?;
        let liquid = unsafe { create_pixel(&device, shaders::LIQUIDSTUDIO) }?;
        let frosted = unsafe { create_pixel(&device, shaders::FROSTED) }?;
        let constants = unsafe {
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<GlassConstants>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            let mut buffer = None;
            device
                .CreateBuffer(&desc, None, Some(&mut buffer))
                .map_err(|error| format!("create D05 constant buffer: {error:?}"))?;
            buffer.ok_or_else(|| "create D05 constant buffer returned null".to_string())?
        };
        let sampler = unsafe {
            let desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut sampler = None;
            device
                .CreateSamplerState(&desc, Some(&mut sampler))
                .map_err(|error| format!("create D05 sampler: {error:?}"))?;
            sampler.ok_or_else(|| "create D05 sampler returned null".to_string())?
        };
        let rasterizer = unsafe {
            let desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            };
            let mut rasterizer = None;
            device
                .CreateRasterizerState(&desc, Some(&mut rasterizer))
                .map_err(|error| format!("create D05 rasterizer: {error:?}"))?;
            rasterizer.ok_or_else(|| "create D05 rasterizer returned null".to_string())?
        };
        Ok(Self {
            device,
            context,
            vertex,
            liquid,
            frosted,
            constants,
            sampler,
            rasterizer,
            size: None,
            source: None,
            source_view: None,
            output: None,
            target: None,
            staging: None,
            studio_cache: RefCell::new(Vec::with_capacity(64)),
        })
    }

    fn studio_shape(&self, lens_width: f32, lens_height: f32, radius: f32, scale: f32) -> StudioShape {
        let key = [
            lens_width.to_bits(),
            lens_height.to_bits(),
            radius.to_bits(),
            scale.to_bits(),
        ];
        let mut cache = self.studio_cache.borrow_mut();
        if let Some((_, shape)) = cache.iter().find(|(k, _)| *k == key) {
            return *shape;
        }
        let shape = build_studio_shape(lens_width, lens_height, radius, scale);
        if cache.len() >= 128 {
            cache.remove(0);
        }
        cache.push((key, shape));
        shape
    }

    pub(crate) fn render(
        &mut self,
        backdrop: &[u32],
        wh: [usize; 2],
        bounds: [i32; 4],
        dpi: u32,
        mode: Mode,
    ) -> Result<Vec<u32>, String> {
        validate(backdrop, wh, bounds, dpi)?;
        if mode == Mode::Transparent {
            return Ok(backdrop.to_vec());
        }
        if mode == Mode::Solid {
            let pixels = render_solid_overlay(wh, bounds, dpi);
            return Ok(composite(backdrop, &pixels));
        }
        self.upload(backdrop, wh)?;
        self.draw_resident(bounds, dpi, mode)?;
        let pixels = unsafe { self.readback(wh) }?;
        Ok(composite(backdrop, &pixels))
    }

    pub(crate) fn device(&self) -> &ID3D11Device {
        &self.device
    }

    pub(crate) fn upload(
        &mut self,
        backdrop: &[u32],
        wh: [usize; 2],
    ) -> Result<ID3D11Texture2D, String> {
        if wh.contains(&0) || wh[0].checked_mul(wh[1]) != Some(backdrop.len()) {
            return Err("invalid resident backdrop dimensions".into());
        }
        self.ensure_targets(wh)?;
        unsafe {
            self.context.UpdateSubresource(
                self.source.as_ref().unwrap(),
                0,
                None,
                backdrop.as_ptr().cast(),
                (wh[0] * 4) as u32,
                0,
            );
            self.context
                .GenerateMips(self.source_view.as_ref().unwrap());
        }
        Ok(self.output.as_ref().unwrap().clone())
    }

    pub(crate) fn draw_resident(
        &self,
        bounds: [i32; 4],
        dpi: u32,
        mode: Mode,
    ) -> Result<(), String> {
        let wh = self.size.ok_or("material has no backdrop")?;
        if dpi == 0
            || mode == Mode::Transparent
            || bounds[0] < 0
            || bounds[1] < 0
            || bounds[2] <= bounds[0]
            || bounds[3] <= bounds[1]
            || bounds[2] as usize > wh[0]
            || bounds[3] as usize > wh[1]
        {
            return Err("invalid resident glass pass".into());
        }
        if mode == Mode::Solid {
            let pixels = render_solid_overlay(wh, bounds, dpi);
            unsafe {
                self.context.UpdateSubresource(
                    self.output.as_ref().unwrap(),
                    0,
                    None,
                    pixels.as_ptr().cast(),
                    (wh[0] * 4) as u32,
                    0,
                );
            }
            return Ok(());
        }
        let scale = dpi as f32 / 96.0;
        let studio = if mode == Mode::Liquid {
            let lens_width = (bounds[2] - bounds[0]) as f32;
            let lens_height = (bounds[3] - bounds[1]) as f32;
            self.studio_shape(lens_width, lens_height, 34.0 * scale, scale)
        } else {
            empty_studio_shape()
        };
        unsafe {
            self.draw(wh, &constants(wh, bounds, dpi, mode, studio), mode);
        }
        Ok(())
    }

    fn ensure_targets(&mut self, wh: [usize; 2]) -> Result<(), String> {
        if self.size == Some(wh) {
            return Ok(());
        }
        let [width, height] = wh;
        let width = u32::try_from(width).map_err(|_| "D05 width exceeds u32".to_string())?;
        let height = u32::try_from(height).map_err(|_| "D05 height exceeds u32".to_string())?;
        let texture_base = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 0,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            ..Default::default()
        };
        let texture_output = D3D11_TEXTURE2D_DESC {
            MipLevels: 1,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            MiscFlags: 0,
            ..texture_base
        };
        unsafe {
            let mut source = None;
            self.device
                .CreateTexture2D(&texture_base, None, Some(&mut source))
                .map_err(|error| format!("create D05 source texture: {error:?}"))?;
            let source =
                source.ok_or_else(|| "create D05 source texture returned null".to_string())?;
            let mut source_view = None;
            self.device
                .CreateShaderResourceView(&source, None, Some(&mut source_view))
                .map_err(|error| format!("create D05 source view: {error:?}"))?;
            let source_view =
                source_view.ok_or_else(|| "create D05 source view returned null".to_string())?;
            let mut output = None;
            self.device
                .CreateTexture2D(&texture_output, None, Some(&mut output))
                .map_err(|error| format!("create D05 output texture: {error:?}"))?;
            let output =
                output.ok_or_else(|| "create D05 output texture returned null".to_string())?;
            let mut target = None;
            self.device
                .CreateRenderTargetView(&output, None, Some(&mut target))
                .map_err(|error| format!("create D05 render target: {error:?}"))?;
            let target =
                target.ok_or_else(|| "create D05 render target returned null".to_string())?;
            self.source = Some(source);
            self.source_view = Some(source_view);
            self.output = Some(output);
            self.target = Some(target);
            self.staging = None;
            self.size = Some(wh);
        }
        Ok(())
    }

    unsafe fn draw(&self, wh: [usize; 2], constants: &GlassConstants, mode: Mode) {
        let source_view = self.source_view.as_ref().unwrap();
        let target = self.target.as_ref().unwrap();
        self.context.UpdateSubresource(
            &self.constants,
            0,
            None,
            constants as *const GlassConstants as *const c_void,
            0,
            0,
        );
        self.context
            .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        self.context.VSSetShader(&self.vertex, None);
        let pixel = if mode == Mode::Frosted {
            &self.frosted
        } else {
            &self.liquid
        };
        self.context.PSSetShader(pixel, None);
        self.context
            .PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
        self.context
            .PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
        self.context
            .PSSetShaderResources(0, Some(&[Some(source_view.clone())]));
        self.context.RSSetState(Some(&self.rasterizer));
        self.context.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: wh[0] as f32,
            Height: wh[1] as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]));
        self.context.OMSetRenderTargets(
            Some(&[Some(target.clone())]),
            None::<&windows::Win32::Graphics::Direct3D11::ID3D11DepthStencilView>,
        );
        self.context.OMSetBlendState(
            None::<&windows::Win32::Graphics::Direct3D11::ID3D11BlendState>,
            None,
            u32::MAX,
        );
        self.context
            .ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 0.0]);
        self.context.Draw(3, 0);
        self.context.PSSetShaderResources(0, Some(&[None]));
        self.context.OMSetRenderTargets(
            None,
            None::<&windows::Win32::Graphics::Direct3D11::ID3D11DepthStencilView>,
        );
    }

    unsafe fn readback(&mut self, wh: [usize; 2]) -> Result<Vec<u32>, String> {
        let output = self.output.as_ref().unwrap();
        if self.staging.is_none() {
            let mut texture_base = Default::default();
            output.GetDesc(&mut texture_base);
            let texture_staging = D3D11_TEXTURE2D_DESC {
                MipLevels: 1,
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..texture_base
            };
            let mut staging = None;
            self.device
                .CreateTexture2D(&texture_staging, None, Some(&mut staging))
                .map_err(|error| format!("create D05 staging texture: {error:?}"))?;
            let staging =
                staging.ok_or_else(|| "create D05 staging texture returned null".to_string())?;
            self.staging = Some(staging);
        }
        let staging = self.staging.as_ref().ok_or("null staging texture")?;
        self.context.CopyResource(staging, output);
        let mut mapped = Default::default();
        self.context
            .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|error| format!("map D05 staging texture: {error:?}"))?;
        let mut pixels = vec![0u32; wh[0] * wh[1]];
        for y in 0..wh[1] {
            let row = std::slice::from_raw_parts(
                (mapped.pData as *const u8).add(y * mapped.RowPitch as usize),
                wh[0] * size_of::<u32>(),
            );
            let destination = std::slice::from_raw_parts_mut(
                pixels
                    .as_mut_ptr()
                    .cast::<u8>()
                    .add(y * wh[0] * size_of::<u32>()),
                row.len(),
            );
            destination.copy_from_slice(row);
        }
        self.context.Unmap(staging, 0);
        Ok(pixels)
    }
}

unsafe fn create_vertex(device: &ID3D11Device, code: &[u8]) -> Result<ID3D11VertexShader, String> {
    let mut shader = None;
    device
        .CreateVertexShader(
            code,
            None::<&windows::Win32::Graphics::Direct3D11::ID3D11ClassLinkage>,
            Some(&mut shader),
        )
        .map_err(|error| format!("create D05 vertex shader: {error:?}"))?;
    shader.ok_or_else(|| "create D05 vertex shader returned null".to_string())
}

unsafe fn create_pixel(device: &ID3D11Device, code: &[u8]) -> Result<ID3D11PixelShader, String> {
    let mut shader = None;
    device
        .CreatePixelShader(
            code,
            None::<&windows::Win32::Graphics::Direct3D11::ID3D11ClassLinkage>,
            Some(&mut shader),
        )
        .map_err(|error| format!("create D05 pixel shader: {error:?}"))?;
    shader.ok_or_else(|| "create D05 pixel shader returned null".to_string())
}

fn create_device(driver: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    unsafe {
        let mut device = None;
        let mut context = None;
        D3D11CreateDevice(
            None::<&windows::Win32::Graphics::Dxgi::IDXGIAdapter>,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(|error| format!("D3D11 device creation ({driver:?}): {error:?}"))?;
        match (device, context) {
            (Some(device), Some(context)) => Ok((device, context)),
            _ => Err(format!(
                "D3D11 device creation ({driver:?}) returned null interfaces"
            )),
        }
    }
}

fn validate(backdrop: &[u32], wh: [usize; 2], bounds: [i32; 4], dpi: u32) -> Result<(), String> {
    if wh[0] == 0 || wh[1] == 0 {
        return Err("wh must be non-zero".into());
    }
    if backdrop.len() != wh[0].checked_mul(wh[1]).ok_or("wh overflows pixel count")? {
        return Err("backdrop length does not match wh".into());
    }
    if dpi == 0 {
        return Err("dpi must be non-zero".into());
    }
    if bounds[0] < 0
        || bounds[1] < 0
        || bounds[2] <= bounds[0]
        || bounds[3] <= bounds[1]
        || bounds[2] as usize > wh[0]
        || bounds[3] as usize > wh[1]
    {
        return Err("bounds must be a positive rectangle inside wh".into());
    }
    Ok(())
}

fn composite(backdrop: &[u32], material: &[u32]) -> Vec<u32> {
    backdrop
        .iter()
        .zip(material)
        .map(|(&background, &foreground)| {
            let bg = background.to_le_bytes();
            let fg = foreground.to_le_bytes();
            let inverse_alpha = 255u32 - fg[3] as u32;
            let channel = |index: usize| {
                (fg[index] as u32 + (bg[index] as u32 * inverse_alpha + 127) / 255).min(255) as u8
            };
            u32::from_le_bytes([channel(0), channel(1), channel(2), 255])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_default_constants_match_the_original_cbuffer() {
        assert_eq!(size_of::<GlassConstants>(), 2368);
        let studio = build_studio_shape(457.0, 100.0, 34.0, 1.0);
        let value = constants([860, 332], [202, 72, 659, 172], 96, Mode::Liquid, studio);
        assert_eq!(value.effect, [0.69, 0.18, 1.10, 1.0]);
        assert_eq!(value.optical, [0.0, 3.0, 0.55, 34.0]);
        assert_eq!(value.controls.glass, [20.0, 1.4, 0.05, 7.0]);
        assert_eq!(value.controls.blur, [1.0, 1.0, 90.0, 30.0]);
        assert_eq!(value.controls.glare, [0.0, 0.9, 30.0, 0.2]);
        assert_eq!(value.controls.shadow, [0.15, 25.0, 0.0, 10.0]);
        assert!(value.studio.contour_info[0] >= 8.0);
        assert_eq!(value.studio.contour_info[0] % 4.0, 0.0);
        assert!((value.studio.contour_info[1] - 34.0).abs() < 0.001);
    }

    #[test]
    fn invalid_inputs_are_rejected_and_transparent_preserves_every_bit() {
        assert!(validate(&[], [0, 2], [0, 0, 0, 2], 96).is_err());
        assert!(validate(&[0; 3], [2, 2], [0, 0, 2, 2], 96).is_err());
        assert!(validate(&[0; 4], [2, 2], [0, 0, 2, 2], 0).is_err());
        let source = [0x00112233, 0xffaabbcc, 0x80445566, 0x7f010203];
        assert_eq!(
            composite(&source, &[0; 4]),
            [0xff112233, 0xffaabbcc, 0xff445566, 0xff010203]
        );
    }
}
