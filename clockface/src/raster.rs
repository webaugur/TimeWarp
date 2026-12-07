//! CPU rasterizer for one egui frame.
//!
//! `--screenshot` and the pixel tests use this so the kiosk can be checked
//! without a display, on both the eframe and the eboard builds. Tessellated
//! meshes are in points; vertex color is multiplied by the texture in gamma
//! space, then blended premultiplied (`src + dst * (1 - src_a)`).

use std::collections::HashMap;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use chrono::{DateTime, Local};
use egui::epaint::{Color32, ImageData, ImageDelta, Primitive, Vertex};
use egui::{ClippedPrimitive, Context, Pos2, Rect, TextureId, Vec2};

use crate::fonts::install_fonts;
use crate::kiosk::{self, KioskModel};
use crate::settings::Place;

/// Render the clock on a black framebuffer. Row-major RGBA8, origin top-left.
pub fn render_rgba(
    width: u32,
    height: u32,
    center: Pos2,
    diameter: f32,
    now: DateTime<Local>,
    place: &Place,
) -> Result<Vec<u8>, String> {
    render_rgba_with(width, height, center, diameter, now, place, None, None)
}

pub fn render_rgba_with(
    width: u32,
    height: u32,
    center: Pos2,
    diameter: f32,
    now: DateTime<Local>,
    place: &Place,
    sun: Option<std::sync::Arc<crate::sun_image::SunImage>>,
    almanac: Option<&crate::timewarp::Almanac>,
) -> Result<Vec<u8>, String> {
    let mut model = KioskModel::for_screenshot(now, place);
    model.sun = sun;
    if let Some(almanac) = almanac {
        if almanac.from_timewarp {
            model.events = almanac.events.clone();
            model.sky = almanac.sky.clone();
            model.cycles = almanac.cycles.clone();
        }
        if !almanac.fault.is_empty() {
            model.status.alert = almanac.fault.clone();
        }
    }
    rasterize(width, height, |painter, screen| {
        kiosk::paint(painter, screen, center, diameter, &model);
    })
}

/// Static layers only (no hands). The kiosk uploads this once per board change.
pub(crate) fn render_static(
    width: u32,
    height: u32,
    center: Pos2,
    diameter: f32,
    model: &KioskModel,
) -> Result<Vec<u8>, String> {
    rasterize(width, height, |painter, screen| {
        kiosk::paint_static(painter, screen, center, diameter, model);
    })
}

fn rasterize(
    width: u32,
    height: u32,
    draw: impl FnOnce(&egui::Painter, Rect),
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return Err(format!("screenshot size {width}x{height} is out of range"));
    }
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "screenshot dimensions overflow".to_owned())?;

    let ctx = Context::default();
    install_fonts(&ctx);
    ctx.set_pixels_per_point(1.0);

    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(width as f32, height as f32));
    let mut input = egui::RawInput::default();
    input.screen_rect = Some(screen);
    input.predicted_dt = 1.0 / 60.0;
    input.viewports.insert(
        egui::ViewportId::ROOT,
        egui::ViewportInfo {
            inner_rect: Some(screen),
            native_pixels_per_point: Some(1.0),
            ..Default::default()
        },
    );

    let mut draw = Some(draw);
    let output = ctx.run_pass(input, |ctx| {
        let painter = ctx.layer_painter(egui::LayerId::background());
        if let Some(draw) = draw.take() {
            draw(&painter, screen);
        }
    });

    let mut textures = TextureSet::default();
    textures.apply(output.textures_delta);
    let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);

    let mut buf = vec![0u8; pixels];
    for pixel in buf.chunks_exact_mut(4) {
        pixel[2] = 0;
        pixel[3] = 255;
    }
    for clipped in primitives {
        paint_primitive(&mut buf, width, height, &clipped, &textures);
    }
    Ok(buf)
}

/// One egui context for the plate worker. Fonts are installed once.
pub(crate) struct SoftwareRaster {
    ctx: Context,
    textures: TextureSet,
    buf: Vec<u8>,
    /// Pixels left transparent (alpha 0) before painting, for the video window.
    clear_window: Option<crate::plate::PxRect>,
}

impl SoftwareRaster {
    pub(crate) fn new() -> Self {
        let ctx = Context::default();
        install_fonts(&ctx);
        ctx.set_pixels_per_point(1.0);
        Self {
            ctx,
            textures: TextureSet::default(),
            buf: Vec::new(),
            clear_window: None,
        }
    }

    /// The whole static plate, opaque, origin top-left. Same pixels as
    /// [`render_static`].
    pub(crate) fn paint_static(
        &mut self,
        width: u32,
        height: u32,
        center: Pos2,
        diameter: f32,
        model: &KioskModel,
    ) -> Result<Vec<u8>, String> {
        self.paint(width, height, |painter, screen| {
            kiosk::paint_static(painter, screen, center, diameter, model);
        })?;
        Ok(self.buf.clone())
    }

    /// Any drawing, opaque black underneath, as RGBA.
    pub(crate) fn paint_with(
        &mut self,
        width: u32,
        height: u32,
        draw: impl FnOnce(&egui::Painter, Rect),
    ) -> Result<Vec<u8>, String> {
        self.paint(width, height, draw)?;
        Ok(self.buf.clone())
    }

    /// The static plate with the landscape video window transparent, as
    /// straight (not premultiplied) RGBA, ready for PNG. Outside the window,
    /// and everywhere on a layout without one, the pixels match
    /// [`Self::paint_static`]. Inside it, the dial, gauges and status bar keep
    /// their antialiased edges as partial alpha over the video.
    pub(crate) fn paint_static_windowed(
        &mut self,
        width: u32,
        height: u32,
        center: Pos2,
        diameter: f32,
        model: &KioskModel,
    ) -> Result<(Vec<u8>, Option<crate::plate::PxRect>), String> {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(width as f32, height as f32));
        let window = crate::layout::KioskLayout::new(screen, center, diameter)
            .window
            .map(|w| crate::plate::PxRect::from_egui(w, width, height))
            .filter(|w| !w.is_empty());
        self.clear_window = window;
        let result = self.paint(width, height, |painter, screen| {
            kiosk::paint_static_windowed(painter, screen, center, diameter, model);
        });
        self.clear_window = None;
        result?;
        let mut out = self.buf.clone();
        if let Some(w) = window {
            for y in w.y..w.bottom() {
                let row = (y * width) as usize * 4;
                for x in w.x..w.x + w.w {
                    let i = row + x as usize * 4;
                    let a = out[i + 3] as u32;
                    if a == 0 {
                        out[i] = 0;
                        out[i + 1] = 0;
                        out[i + 2] = 0;
                    } else if a < 255 {
                        for c in 0..3 {
                            out[i + c] = ((out[i + c] as u32 * 255 + a / 2) / a).min(255) as u8;
                        }
                    }
                }
            }
        }
        Ok((out, window))
    }

    /// Boards and the status bar only. Each returned patch is the panel
    /// interior, which does not depend on the face underneath it.
    pub(crate) fn paint_light(
        &mut self,
        width: u32,
        height: u32,
        center: Pos2,
        diameter: f32,
        model: &KioskModel,
        layers: u16,
    ) -> Result<Vec<crate::plate::Patch>, String> {
        self.paint(width, height, |painter, screen| {
            kiosk::paint_light(painter, screen, center, diameter, model, layers);
        })?;
        let mut patches = Vec::new();
        for (layer, use_panel) in [
            (crate::plate::Layer::BoardLeft, true),
            (crate::plate::Layer::ClockRow, false),
            (crate::plate::Layer::BoardRight, true),
            (crate::plate::Layer::Status, true),
        ] {
            if layers & layer.bit() == 0 {
                continue;
            }
            if layer == crate::plate::Layer::ClockRow
                && layers & crate::plate::Layer::BoardLeft.bit() != 0
            {
                continue;
            }
            let rect = if use_panel {
                kiosk::panel_px(layer, width, height, center, diameter)
            } else {
                kiosk::layer_px(layer, width, height, center, diameter)
            };
            patches.push(crop_patch(layer, &self.buf, width, rect));
        }
        Ok(patches)
    }

    /// Board fill, unlit lamps, and the clock heading. The row is opaque, so
    /// these pixels match the same row of a full plate.
    pub(crate) fn paint_clock_strip(
        &mut self,
        width: u32,
        height: u32,
        center: Pos2,
        diameter: f32,
        model: &KioskModel,
    ) -> Result<crate::plate::Patch, String> {
        let rect = kiosk::layer_px(
            crate::plate::Layer::ClockRow,
            width,
            height,
            center,
            diameter,
        );
        self.paint(width, height, |painter, screen| {
            kiosk::paint_clock_strip(painter, screen, center, diameter, model);
        })?;
        Ok(crop_patch(
            crate::plate::Layer::ClockRow,
            &self.buf,
            width,
            rect,
        ))
    }

    fn paint(
        &mut self,
        width: u32,
        height: u32,
        draw: impl FnOnce(&egui::Painter, Rect),
    ) -> Result<(), String> {
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err(format!("plate size {width}x{height} is out of range"));
        }
        let pixels = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "plate dimensions overflow".to_owned())?;
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(width as f32, height as f32));
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(screen);
        input.predicted_dt = 1.0 / 60.0;
        input.viewports.insert(
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                inner_rect: Some(screen),
                native_pixels_per_point: Some(1.0),
                ..Default::default()
            },
        );
        let mut draw = Some(draw);
        let output = self.ctx.run_pass(input, |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            if let Some(draw) = draw.take() {
                draw(&painter, screen);
            }
        });
        self.textures.apply(output.textures_delta);
        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        if self.buf.len() != pixels {
            self.buf.resize(pixels, 0);
        }
        for pixel in self.buf.chunks_exact_mut(4) {
            pixel[0] = 0;
            pixel[1] = 0;
            pixel[2] = 0;
            pixel[3] = 255;
        }
        if let Some(w) = self.clear_window {
            for y in w.y..w.bottom().min(height) {
                let start = ((y * width + w.x) * 4) as usize;
                let end = start + (w.w.min(width.saturating_sub(w.x)) * 4) as usize;
                self.buf[start..end].fill(0);
            }
        }
        for clipped in primitives {
            paint_primitive(&mut self.buf, width, height, &clipped, &self.textures);
        }
        Ok(())
    }
}

fn crop_patch(
    layer: crate::plate::Layer,
    buf: &[u8],
    width: u32,
    rect: crate::plate::PxRect,
) -> crate::plate::Patch {
    if rect.is_empty() {
        return crate::plate::Patch::empty(layer);
    }
    let mut rgba = Vec::with_capacity(rect.w as usize * rect.h as usize * 4);
    for y in rect.y..rect.bottom() {
        let start = ((y * width + rect.x) * 4) as usize;
        let end = start + rect.w as usize * 4;
        rgba.extend_from_slice(&buf[start..end]);
    }
    crate::plate::Patch {
        layer,
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
        rgba,
    }
}

pub fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    if rgba.len() != width as usize * height as usize * 4 {
        return Err("PNG buffer length does not match the image size".into());
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("creating {}: {err}", parent.display()))?;
        }
    }
    let file = File::create(path).map_err(|err| format!("creating {}: {err}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|err| format!("png header: {err}"))?;
    writer
        .write_image_data(rgba)
        .map_err(|err| format!("png body: {err}"))?;
    Ok(())
}

#[derive(Default)]
struct TextureSet {
    textures: HashMap<TextureId, Atlas>,
}

struct Atlas {
    width: usize,
    height: usize,
    /// Premultiplied sRGBA, row-major.
    pixels: Vec<[u8; 4]>,
}

impl TextureSet {
    fn apply(&mut self, mut delta: egui::TexturesDelta) {
        for (id, images) in std::mem::take(&mut delta.set) {
            for image in images {
                self.apply_one(id, image);
            }
        }
        for id in std::mem::take(&mut delta.free) {
            self.textures.remove(&id);
        }
    }

    fn apply_one(&mut self, id: TextureId, delta: ImageDelta) {
        let (width, height, pixels) = decode_image(&delta.image);
        match delta.pos {
            None => {
                self.textures.insert(
                    id,
                    Atlas {
                        width,
                        height,
                        pixels,
                    },
                );
            }
            Some([x, y]) => {
                let atlas = self.textures.entry(id).or_insert_with(|| Atlas {
                    width: x + width,
                    height: y + height,
                    pixels: vec![[0, 0, 0, 0]; (x + width) * (y + height)],
                });
                atlas.ensure_size(x + width, y + height);
                atlas.blit(x, y, width, height, &pixels);
            }
        }
    }

    fn sample(&self, id: TextureId, uv: [f32; 2]) -> [f32; 4] {
        let Some(atlas) = self.textures.get(&id) else {
            return [1.0, 1.0, 1.0, 1.0];
        };
        if atlas.width == 0 || atlas.height == 0 {
            return [1.0, 1.0, 1.0, 1.0];
        }
        let x = (uv[0] * atlas.width as f32 - 0.5).clamp(0.0, atlas.width as f32 - 1.0);
        let y = (uv[1] * atlas.height as f32 - 0.5).clamp(0.0, atlas.height as f32 - 1.0);
        let x0 = x.floor() as usize;
        let y0 = y.floor() as usize;
        let x1 = (x0 + 1).min(atlas.width - 1);
        let y1 = (y0 + 1).min(atlas.height - 1);
        let tx = x - x0 as f32;
        let ty = y - y0 as f32;
        let c00 = texel(atlas, x0, y0);
        let c10 = texel(atlas, x1, y0);
        let c01 = texel(atlas, x0, y1);
        let c11 = texel(atlas, x1, y1);
        let mut out = [0.0; 4];
        for i in 0..4 {
            let top = c00[i] + (c10[i] - c00[i]) * tx;
            let bot = c01[i] + (c11[i] - c01[i]) * tx;
            out[i] = top + (bot - top) * ty;
        }
        out
    }
}

fn texel(atlas: &Atlas, x: usize, y: usize) -> [f32; 4] {
    let p = atlas.pixels[y * atlas.width + x];
    [
        p[0] as f32 / 255.0,
        p[1] as f32 / 255.0,
        p[2] as f32 / 255.0,
        p[3] as f32 / 255.0,
    ]
}

impl Atlas {
    fn ensure_size(&mut self, width: usize, height: usize) {
        if width <= self.width && height <= self.height {
            return;
        }
        let new_w = width.max(self.width);
        let new_h = height.max(self.height);
        let mut next = vec![[0, 0, 0, 0]; new_w * new_h];
        for y in 0..self.height {
            let src = y * self.width;
            let dst = y * new_w;
            next[dst..dst + self.width].copy_from_slice(&self.pixels[src..src + self.width]);
        }
        self.width = new_w;
        self.height = new_h;
        self.pixels = next;
    }

    fn blit(&mut self, x: usize, y: usize, width: usize, height: usize, pixels: &[[u8; 4]]) {
        for row in 0..height {
            let dst = (y + row) * self.width + x;
            let src = row * width;
            self.pixels[dst..dst + width].copy_from_slice(&pixels[src..src + width]);
        }
    }
}

fn decode_image(image: &ImageData) -> (usize, usize, Vec<[u8; 4]>) {
    let ImageData::Color(image) = image;
    let pixels = image
        .pixels
        .iter()
        .map(Color32::to_array)
        .collect::<Vec<_>>();
    (image.width(), image.height(), pixels)
}

fn paint_primitive(
    buf: &mut [u8],
    width: u32,
    height: u32,
    clipped: &ClippedPrimitive,
    textures: &TextureSet,
) {
    let Primitive::Mesh(mesh) = &clipped.primitive else {
        return;
    };
    let clip = scissor(clipped.clip_rect, width, height);
    let indices = &mesh.indices;
    let vertices = &mesh.vertices;
    let mut i = 0;
    while i + 2 < indices.len() {
        let a = indices[i] as usize;
        let b = indices[i + 1] as usize;
        let c = indices[i + 2] as usize;
        i += 3;
        if a >= vertices.len() || b >= vertices.len() || c >= vertices.len() {
            continue;
        }
        fill_triangle(
            buf,
            width,
            height,
            clip,
            textures,
            mesh.texture_id,
            &vertices[a],
            &vertices[b],
            &vertices[c],
        );
    }
}

#[derive(Clone, Copy)]
struct Scissor {
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
}

fn scissor(clip: Rect, width: u32, height: u32) -> Scissor {
    // Match egui_glow: the clip rect is in points and the scissor is rounded pixels.
    let min_x = (clip.min.x).round() as i32;
    let min_y = (clip.min.y).round() as i32;
    let max_x = (clip.max.x).round() as i32;
    let max_y = (clip.max.y).round() as i32;
    Scissor {
        min_x: min_x.clamp(0, width as i32),
        min_y: min_y.clamp(0, height as i32),
        max_x: max_x.clamp(0, width as i32),
        max_y: max_y.clamp(0, height as i32),
    }
}

fn fill_triangle(
    buf: &mut [u8],
    width: u32,
    height: u32,
    clip: Scissor,
    textures: &TextureSet,
    texture: TextureId,
    v0: &Vertex,
    v1: &Vertex,
    v2: &Vertex,
) {
    let area = edge(v0.pos, v1.pos, v2.pos);
    if area.abs() < 1e-4 {
        return;
    }
    let min_x = v0.pos.x.min(v1.pos.x).min(v2.pos.x).floor() as i32;
    let max_x = v0.pos.x.max(v1.pos.x).max(v2.pos.x).ceil() as i32;
    let min_y = v0.pos.y.min(v1.pos.y).min(v2.pos.y).floor() as i32;
    let max_y = v0.pos.y.max(v1.pos.y).max(v2.pos.y).ceil() as i32;
    let min_x = min_x.max(clip.min_x).max(0);
    let min_y = min_y.max(clip.min_y).max(0);
    let max_x = max_x.min(clip.max_x).min(width as i32);
    let max_y = max_y.min(clip.max_y).min(height as i32);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    // Barycentric edge functions. d(edge(b, c, p))/dx = c.y - b.y, /dy = b.x - c.x.
    let e0_dx = v2.pos.y - v1.pos.y;
    let e1_dx = v0.pos.y - v2.pos.y;
    let e2_dx = v1.pos.y - v0.pos.y;
    let e0_dy = v1.pos.x - v2.pos.x;
    let e1_dy = v2.pos.x - v0.pos.x;
    let e2_dy = v0.pos.x - v1.pos.x;

    let origin = Pos2::new(min_x as f32 + 0.5, min_y as f32 + 0.5);
    let mut row0 = edge(v1.pos, v2.pos, origin);
    let mut row1 = edge(v2.pos, v0.pos, origin);
    let mut row2 = edge(v0.pos, v1.pos, origin);

    let c0 = color_of(v0);
    let c1 = color_of(v1);
    let c2 = color_of(v2);
    let uv0 = uv_of(v0);
    let uv1 = uv_of(v1);
    let uv2 = uv_of(v2);
    let inv_area = 1.0 / area;
    let stride = width as usize * 4;

    for y in min_y..max_y {
        let mut w0 = row0;
        let mut w1 = row1;
        let mut w2 = row2;
        let row = y as usize * stride;
        for x in min_x..max_x {
            let inside =
                (w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0) || (w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0);
            if inside {
                let b0 = w0 * inv_area;
                let b1 = w1 * inv_area;
                let b2 = w2 * inv_area;
                let mut color = [0.0; 4];
                let mut uv = [0.0; 2];
                for i in 0..4 {
                    color[i] = b0 * c0[i] + b1 * c1[i] + b2 * c2[i];
                }
                for i in 0..2 {
                    uv[i] = b0 * uv0[i] + b1 * uv1[i] + b2 * uv2[i];
                }
                let tex = textures.sample(texture, uv);
                let src = [
                    color[0] * tex[0],
                    color[1] * tex[1],
                    color[2] * tex[2],
                    color[3] * tex[3],
                ];
                blend(
                    &mut buf[row + x as usize * 4..row + x as usize * 4 + 4],
                    src,
                    dither_offset(x, y),
                );
            }
            w0 += e0_dx;
            w1 += e1_dx;
            w2 += e2_dx;
        }
        row0 += e0_dy;
        row1 += e1_dy;
        row2 += e2_dy;
    }
}

fn edge(a: Pos2, b: Pos2, p: Pos2) -> f32 {
    (p.x - a.x) * (b.y - a.y) - (p.y - a.y) * (b.x - a.x)
}

fn color_of(v: &Vertex) -> [f32; 4] {
    let [r, g, b, a] = v.color.to_array();
    [
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    ]
}

fn uv_of(v: &Vertex) -> [f32; 2] {
    [v.uv.x, v.uv.y]
}

fn blend(dst: &mut [u8], src: [f32; 4], dither: f32) {
    let sa = src[3];
    if sa <= 0.0 {
        return;
    }
    if sa >= 0.999 {
        dst[0] = to_u8(src[0], dither);
        dst[1] = to_u8(src[1], dither);
        dst[2] = to_u8(src[2], dither);
        dst[3] = to_u8(sa, 0.0);
        return;
    }
    let inv = 1.0 - sa;
    for i in 0..3 {
        let d = dst[i] as f32 / 255.0;
        dst[i] = to_u8(src[i] + d * inv, dither);
    }
    let da = dst[3] as f32 / 255.0;
    dst[3] = to_u8(sa + da * inv, 0.0);
}

/// Ordered (8x8 Bayer) dither, in units of one 8-bit level, range (-0.5, 0.5).
///
/// The inner dial (`roman::paint_brass`) is a shallow cream-to-amber wash:
/// about 8 levels of green/blue spread over ~50 px, so plain rounding leaves
/// flat bands 4-7 px wide with hard ring edges. Offsetting each pixel by a
/// Bayer threshold before rounding turns those edges into a fine stipple that
/// reads as a smooth blend. Alpha is not dithered.
fn dither_offset(x: i32, y: i32) -> f32 {
    const BAYER8: [[u8; 8]; 8] = [
        [0, 32, 8, 40, 2, 34, 10, 42],
        [48, 16, 56, 24, 50, 18, 58, 26],
        [12, 44, 4, 36, 14, 46, 6, 38],
        [60, 28, 52, 20, 62, 30, 54, 22],
        [3, 35, 11, 43, 1, 33, 9, 41],
        [51, 19, 59, 27, 49, 17, 57, 25],
        [15, 47, 7, 39, 13, 45, 5, 37],
        [63, 31, 55, 23, 61, 29, 53, 21],
    ];
    let v = BAYER8[(y & 7) as usize][(x & 7) as usize] as f32;
    (v + 0.5) / 64.0 - 0.5
}

fn to_u8(value: f32, dither: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5 + dither).clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roman::{direction, screenshot_time, RomanClockStyle};
    use crate::Settings;

    #[test]
    fn portrait_ring_is_unclipped_and_the_boards_show_lamps() {
        let width = 640u32;
        let height = 800u32;
        let settings = Settings::default();
        let viewport = Vec2::new(width as f32, height as f32);
        let (center, diameter) = settings.placement(viewport);
        let rgba = render_rgba(
            width,
            height,
            center,
            diameter,
            screenshot_time(),
            &settings.place,
        )
        .unwrap();
        let radius = diameter * 0.5;
        let top = at_pos(
            &rgba,
            width,
            height,
            center + direction(0.0) * (1.12 * radius),
        );
        assert!(
            top[0] > 40 || top[1] > 40,
            "the ring at 12 o'clock should be lit chrome, got {top:?}"
        );
        let left = at_pos(
            &rgba,
            width,
            height,
            center + direction(270.0) * (1.12 * radius),
        );
        assert!(
            left[0] as u16 + left[1] as u16 + left[2] as u16 > 40,
            "the ring at 9 o'clock should not be clipped, got {left:?}"
        );
        let screen = Rect::from_min_size(Pos2::ZERO, viewport);
        let layout = crate::layout::KioskLayout::new(screen, center, diameter);
        let board = layout.boxes[0];
        let mut amber = 0u32;
        let x0 = board.left().clamp(0.0, width as f32) as i32;
        let x1 = board.right().clamp(0.0, width as f32) as i32;
        let y0 = board.top().clamp(0.0, height as f32) as i32;
        let y1 = board.bottom().clamp(0.0, height as f32) as i32;
        for y in y0..y1 {
            for x in x0..x1 {
                let px = at(&rgba, width, x, y);
                if px[0] > 200 && px[1] > 100 && px[2] < 90 {
                    amber += 1;
                }
            }
        }
        assert!(
            amber > 30,
            "left board should show amber lamps, found {amber} (diameter {diameter})"
        );
    }

    #[test]
    fn screenshot_frame_matches_the_spec_colors() {
        let width = 1000;
        let height = 820;
        let settings = Settings::default();
        let center = settings.center(Vec2::new(width as f32, height as f32));
        let diameter = settings.diameter;
        let rgba = render_rgba(
            width,
            height,
            center,
            diameter,
            screenshot_time(),
            &settings.place,
        )
        .unwrap();
        let r = diameter * 0.5;

        let corner = at(&rgba, width, width as i32 - 8, 6);
        assert_eq!(
            corner,
            [0, 0, 0, 255],
            "background should be black, got {corner:?}"
        );

        // Cream-to-amber dial, clear of the aperture (0.64 R) and the numeral band.
        let dial_a = at_pos(&rgba, width, height, center + direction(315.0) * (0.67 * r));
        let dial_b = at_pos(&rgba, width, height, center + direction(135.0) * (0.67 * r));
        let lum = |px: [u8; 4]| px[0] as i32 + px[1] as i32 + px[2] as i32;
        assert!(
            (lum(dial_a) - lum(dial_b)).abs() < 12,
            "the dial is radial, not a lit brass dish: {dial_a:?} vs {dial_b:?}"
        );
        assert!(
            dial_a[0] > 230 && dial_a[1] > 190 && dial_a[0] as i32 > dial_a[2] as i32 + 40,
            "dial should be warm cream, got {dial_a:?}"
        );
        let rim = at_pos(&rgba, width, height, center + direction(20.0) * (0.99 * r));
        assert!(
            rim[0] > 230 && rim[1] > 170 && rim[0] as i32 > rim[2] as i32 + 40,
            "the outer rim should stay warm amber, got {rim:?}"
        );

        // Lower half is the overcast January sky, below the thin black fade.
        // Off the temperature caption, which sits on the vertical center.
        let sky = at_pos(&rgba, width, height, center + direction(165.0) * (0.32 * r));
        let sky_lum = sky[0] as i32 + sky[1] as i32 + sky[2] as i32;
        assert!(
            sky_lum > 80 && (sky[2] as i32 - sky[0] as i32).abs() < 50,
            "lower half should be a grey sky, got {sky:?}"
        );
        let horizon = at_pos(
            &rgba,
            width,
            height,
            egui::Pos2::new(center.x + 0.22 * r, center.y + 0.012 * r),
        );
        assert!(
            lum(horizon) + 30 < sky_lum,
            "the horizon band should fade toward black, horizon {horizon:?} sky {sky:?}"
        );
        // Upper-left quarter is solid black, off the sun disc and the hands.
        let space = at_pos(&rgba, width, height, center + direction(345.0) * (0.12 * r));
        assert!(
            space[0] < 20 && space[1] < 20 && space[2] < 20,
            "upper quarter should be black, got {space:?}"
        );

        let wedge = at_pos(&rgba, width, height, center + direction(225.0) * (1.40 * r));
        assert!(
            wedge[0] < 12 && wedge[1] < 12 && wedge[2] < 12,
            "lower corner outside the trough should be black, got {wedge:?}"
        );
        let past_left = at_pos(
            &rgba,
            width,
            height,
            egui::Pos2::new(center.x - r - 4.0, center.y + 0.15 * r),
        );
        let past_black = past_left[0] < 12 && past_left[1] < 12 && past_left[2] < 12;
        assert!(
            !past_black,
            "the ring continues past the dial edge, got {past_left:?}"
        );
        // The dial's amber meets the trough. Sky or a black ring in between is a gap.
        let rim = at_pos(&rgba, width, height, center + direction(225.0) * (0.97 * r));
        assert!(
            rim[0] > 230 && rim[1] > 170 && rim[0] as i32 > rim[2] as i32 + 40,
            "inside the dial should stay warm amber, got {rim:?}"
        );
        let seam = at_pos(
            &rgba,
            width,
            height,
            center + direction(225.0) * (1.008 * r),
        );
        let sky = seam[2] as i32 > seam[0] as i32 + 20 && seam[2] > 100;
        let black = seam[0] < 20 && seam[1] < 20 && seam[2] < 20;
        assert!(
            !sky && !black,
            "the dial should meet the trough with no gap, got {seam:?}"
        );

        let style = RomanClockStyle::default();
        let (hour, minute, second) = crate::hand_angles(screenshot_time(), &style);
        assert!((second - 222.0).abs() < 0.01);
        let _ = (hour, minute);
        assert!(
            near_color(
                &rgba,
                width,
                height,
                center + direction(second) * (0.45 * r),
                [255, 0, 0],
                40
            ),
            "second hand should be red"
        );
        assert!(
            near_color(
                &rgba,
                width,
                height,
                center + direction(minute) * (0.50 * r),
                [220, 150, 30],
                80
            ),
            "minute hand should be gold"
        );
        let wind = at_pos(&rgba, width, height, center + direction(300.0) * (0.40 * r));
        assert!(
            wind[1] > 180
                && wind[1] as i32 > wind[0] as i32 + 40
                && wind[1] as i32 > wind[2] as i32 + 40,
            "wind hand from 300° should be bright green, got {wind:?}"
        );

        let numeral = center + direction(0.0) * (style.numeral_radius * r);
        let black = count_near(&rgba, width, height, numeral, 0.12 * r, [0, 0, 0], 28);
        assert!(
            black > 40,
            "XII should be solid black, found {black} pixels"
        );
        // Thursday morning: the mark just past 12 is Saturn indigo, and the
        // mark at 216° (36 minutes) is still Mars red.
        let early = at_pos(
            &rgba,
            width,
            height,
            center + direction(6.0) * (style.minute_tick.distance * r),
        );
        assert!(
            early[2] > early[0] && early[2] > early[1] && early[2] > 40,
            "1-minute tick past 12 should be Saturn indigo, got {early:?}"
        );
        let mars = at_pos(
            &rgba,
            width,
            height,
            center + direction(216.0) * (style.minute_tick.distance * r),
        );
        assert!(
            mars[0] > 160
                && mars[0] as i32 > mars[1] as i32 + 60
                && mars[0] as i32 > mars[2] as i32 + 60,
            "1-minute tick at 216° should be Mars red, got {mars:?}"
        );

        // Head and tail of the same pin. The tail is the part that vanished into
        // the brass and made the screenshot look like a short nub.
        for (degrees, dist) in [
            (30.0_f32, style.hour_tick.distance),
            (
                30.0,
                style.hour_tick.distance - style.hour_tick.inward * 0.55,
            ),
            (180.0, style.quarter_tick.distance),
        ] {
            let drop = at_pos(
                &rgba,
                width,
                height,
                center + direction(degrees) * (dist * r),
            );
            assert!(
                drop[0] > 180 && drop[1] > 140 && drop[0] as i32 + 15 > drop[2] as i32,
                "gold pin at {degrees} deg, {dist:.2} R should be gold, got {drop:?}"
            );
        }
    }

    fn at(buf: &[u8], width: u32, x: i32, y: i32) -> [u8; 4] {
        let i = (y as usize * width as usize + x as usize) * 4;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    }

    fn at_pos(buf: &[u8], width: u32, height: u32, p: Pos2) -> [u8; 4] {
        let x = (p.x.floor() as i32).clamp(0, width as i32 - 1);
        let y = (p.y.floor() as i32).clamp(0, height as i32 - 1);
        at(buf, width, x, y)
    }

    fn near_color(buf: &[u8], width: u32, height: u32, p: Pos2, expect: [u8; 3], tol: i32) -> bool {
        let x0 = p.x.floor() as i32;
        let y0 = p.y.floor() as i32;
        for dy in -2..=2 {
            for dx in -2..=2 {
                let x = x0 + dx;
                let y = y0 + dy;
                if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
                    continue;
                }
                let px = at(buf, width, x, y);
                if (px[0] as i32 - expect[0] as i32).abs() <= tol
                    && (px[1] as i32 - expect[1] as i32).abs() <= tol
                    && (px[2] as i32 - expect[2] as i32).abs() <= tol
                {
                    return true;
                }
            }
        }
        false
    }

    fn count_near(
        buf: &[u8],
        width: u32,
        height: u32,
        center: Pos2,
        radius: f32,
        expect: [u8; 3],
        tol: i32,
    ) -> usize {
        let x0 = (center.x - radius).floor().max(0.0) as i32;
        let y0 = (center.y - radius).floor().max(0.0) as i32;
        let x1 = (center.x + radius).ceil().min(width as f32 - 1.0) as i32;
        let y1 = (center.y + radius).ceil().min(height as f32 - 1.0) as i32;
        let mut n = 0;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let px = at(buf, width, x, y);
                if (px[0] as i32 - expect[0] as i32).abs() <= tol
                    && (px[1] as i32 - expect[1] as i32).abs() <= tol
                    && (px[2] as i32 - expect[2] as i32).abs() <= tol
                {
                    n += 1;
                }
            }
        }
        n
    }

    /// TV landscape (1920x1080): boards in the side margins, the dial where the
    /// column layout puts it, and with `window` a transparent middle.
    /// `CLOCKFACE_DUMP_DIR=/tmp/x` writes plate.png and plate-window.png.
    #[test]
    fn tv_landscape_boards_and_video_window() {
        let (width, height) = (1920u32, 1080u32);
        let viewport = Vec2::new(width as f32, height as f32);
        let settings = Settings::default();
        let (center, diameter) = settings.placement(viewport);
        let screen = Rect::from_min_size(Pos2::ZERO, viewport);
        let column = crate::layout::KioskLayout::column(screen, center, diameter);
        let layout = crate::layout::KioskLayout::new(screen, center, diameter);
        if !crate::layout::landscape_allowed() {
            return;
        }
        assert!(layout.landscape);
        assert_eq!(layout.center, column.center);
        assert_eq!(layout.radius, column.radius);
        let [left, right] = layout.boxes;
        assert!(left.right() < center.x - 1.4 * layout.radius && right.left() > center.x + 1.4 * layout.radius);
        assert!(left.height() > 0.75 * height as f32, "nearly full height: {left:?}");
        let stage = layout.stage.expect("landscape has a stage");
        assert!(left.bottom() < stage.top() && right.bottom() < stage.top());
        assert!(stage.contains_rect(layout.status), "the marquee is on the stage");
        // Dial, wheels and everything else on screen.
        assert!(center.y - crate::layout::WHEEL_ABOVE * layout.radius >= 0.0);
        assert!(center.y + crate::layout::WHEEL_BELOW * layout.radius <= stage.top());
        assert!(stage.left() < left.left() + 20.0 && stage.right() > right.right() - 20.0);
        let column_pitch = crate::matrix::frame_pitch(crate::layout::fit_diameter(viewport) * 0.5);
        assert!((layout.pitch / column_pitch - 1.5).abs() < 1e-4);
        eprintln!(
            "landscape center {:?} radius {:.1} left {:?} right {:?} status {:?} window {:?} pitch {:.3} (column {:.3})",
            layout.center, layout.radius, left, right, layout.status, layout.window, layout.pitch, column_pitch
        );
        eprintln!("stage {:?}", layout.stage);
        let model = KioskModel::for_screenshot(screenshot_time(), &settings.place);
        let mut raster = SoftwareRaster::new();
        let opaque = raster.paint_static(width, height, center, diameter, &model).unwrap();
        let (windowed, window) = raster
            .paint_static_windowed(width, height, center, diameter, &model)
            .unwrap();
        let window = window.expect("landscape has a window");
        let alpha = |buf: &[u8], x: u32, y: u32| buf[((y * width + x) * 4 + 3) as usize];
        // Brass gears under the dial: opaque brass somewhere on the day wheel's rim.
        if crate::mural::gears_enabled() {
            let [(day, at, _), ..] = crate::mural::train(crate::sky::day_fraction(model.now));
            let c = center + at * layout.radius;
            let hits = (0..360)
                .filter(|deg| {
                    let d = crate::roman::direction(*deg as f32) * (day.pitch * 0.97 * layout.radius);
                    let p = c + d;
                    alpha(&windowed, p.x as u32, p.y as u32) > 200
                })
                .count();
            assert!(hits > 200, "day wheel rim should be solid, {hits}/360");
        }
        // Below the dial in the middle: see-through. The dial center and both boards: opaque.
        // Lower left corner of the window, above the stage, clear of the brass train.
        let below = (window.x + 12, stage.top() as u32 - 20);
        assert!(below.1 < layout.status.top() as u32);
        assert_eq!(alpha(&windowed, below.0, below.1), 0);
        assert_eq!(alpha(&opaque, below.0, below.1), 255);
        assert_eq!(alpha(&windowed, center.x as u32, (center.y - 0.8 * layout.radius) as u32), 255);
        assert_eq!(alpha(&windowed, left.center().x as u32, left.center().y as u32), 255);
        assert_eq!(alpha(&windowed, right.center().x as u32, right.center().y as u32), 255);
        assert_eq!(alpha(&windowed, layout.status.center().x as u32, layout.status.center().y as u32), 255);
        // Outside the window the two plates are the same pixels.
        let stage_mid = (stage.center().x as u32, stage.center().y as u32);
        assert_eq!(alpha(&windowed, stage_mid.0, stage_mid.1), 255, "stage is opaque");
        for (x, y) in [(10u32, 10u32), (300, 540), (1900, 1070), (window.x - 2, 600)] {
            let i = ((y * width + x) * 4) as usize;
            assert_eq!(opaque[i..i + 4], windowed[i..i + 4], "({x},{y})");
        }
        if let Ok(dir) = std::env::var("CLOCKFACE_DUMP_DIR") {
            let dir = std::path::PathBuf::from(dir);
            write_png(&dir.join("plate.png"), width, height, &opaque).unwrap();
            write_png(&dir.join("plate-window.png"), width, height, &windowed).unwrap();
        }
    }
}
