//! Upper quarters: a NOAA sun on the left, a photographed moon on the right.
//!
//! Each quarter is solid black, the space behind the discs.
//! The moon photograph is NASA SVS 5001 (LRO), shaded with the current phase.
//! The unlit side stays a dim photograph (earthshine), never transparent.

use std::sync::OnceLock;

use egui::epaint::Vertex;
use egui::{Color32, Context, Id, Mesh, Painter, Pos2, TextureId, TextureOptions, Vec2};

use crate::draw::paint_pie;
use crate::roman::direction;
use crate::scene::moon_illumination;
use crate::sun_image::{self, SunImage};

const MOON_PNG: &[u8] = include_bytes!("../images/lro-full-moon.png");

/// Bisector distance that sets how far each disc sits from 12 o'clock, horizontally.
const DISC_DISTANCE: f32 = 0.52;
/// Disc center above the 9–3 line, in aperture radii. The middle of the quarter.
const DISC_HEIGHT: f32 = 0.5;
/// Disc radius, in aperture radii. Stays inside the arc and off the diameters.
const DISC_RADIUS: f32 = 0.34;
/// The sun's corona makes the same radius look larger, so the moon is smaller.
const MOON_RADIUS: f32 = DISC_RADIUS * 0.75;
/// Unlit moon, as a fraction of the photograph. Faint, still a surface.
const EARTHSHINE: f32 = 0.28;

pub fn paint(
    painter: &Painter,
    ctx: &Context,
    center: Pos2,
    aperture: f32,
    phase: f64,
    sun: Option<&SunImage>,
) {
    paint_quarter(painter, center, aperture, 270.0, 360.0);
    paint_quarter(painter, center, aperture, 0.0, 90.0);
    let (sun_at, radius) = disc_place(center, aperture, 315.0);
    let (moon_at, _) = disc_place(center, aperture, 45.0);
    if let Some(image) = sun {
        paint_sun_photo(painter, ctx, sun_at, radius, image);
    } else {
        paint_drawn_sun(painter, sun_at, radius);
    }
    paint_moon_photo(painter, ctx, moon_at, aperture * MOON_RADIUS, phase);
}

/// Where the sun disc sits (center, radius), for things drawn beside it.
pub fn sun_place(center: Pos2, aperture: f32) -> (Pos2, f32) {
    disc_place(center, aperture, 315.0)
}

fn disc_place(center: Pos2, aperture: f32, degrees: f32) -> (Pos2, f32) {
    let along = direction(degrees) * (aperture * DISC_DISTANCE);
    (
        Pos2::new(center.x + along.x, center.y - aperture * DISC_HEIGHT),
        aperture * DISC_RADIUS,
    )
}

fn paint_quarter(painter: &Painter, center: Pos2, aperture: f32, start: f32, end: f32) {
    paint_pie(painter, center, aperture, start, end, 24, |_| {
        Color32::BLACK
    });
}

fn paint_sun_photo(painter: &Painter, ctx: &Context, origin: Pos2, radius: f32, image: &SunImage) {
    let color = egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.rgba);
    let texture = ctx.load_texture_cached(
        "clockface-suvi",
        Id::unique(("clockface-suvi", image.stamp)),
        color,
        TextureOptions::LINEAR,
    );
    paint_disc(
        painter,
        origin,
        radius,
        texture.id(),
        |nx, ny| sun_edge(nx, ny),
        |nx, ny| {
            Pos2::new(
                0.5 + nx * sun_image::DISC_RADIUS,
                0.5 + ny * sun_image::DISC_RADIUS,
            )
        },
    );
}

/// Opaque through the disc, then a smooth fade over the outer corona.
/// `from_white_alpha` is premultiplied, so the rim blends into black without a ring.
fn sun_edge(nx: f32, ny: f32) -> Color32 {
    let t = (nx * nx + ny * ny).sqrt();
    const INNER: f32 = 0.82;
    let fade = if t <= INNER {
        1.0
    } else {
        let u = ((t - INNER) / (1.0 - INNER)).clamp(0.0, 1.0);
        let s = u * u * (3.0 - 2.0 * u);
        1.0 - s
    };
    Color32::from_white_alpha((fade * 255.0).round() as u8)
}

/// One sunspot of the fallback face, in sun radii. `y` is positive downward.
struct FallbackSpot {
    x: f32,
    y: f32,
    /// Dark core radius.
    umbra: f32,
    /// Slightly lighter ring around the core, out to this radius.
    penumbra: f32,
    /// Stretch along the spot's long axis (1 = round).
    stretch: f32,
    /// Long-axis direction, radians.
    angle: f32,
    /// Wavy outline strength, so no two spots are the same perfect oval.
    wobble: f32,
    /// Phase of the wavy outline, radians.
    phase: f32,
}

const fn spot(
    x: f32,
    y: f32,
    umbra: f32,
    penumbra: f32,
    stretch: f32,
    angle: f32,
    wobble: f32,
    phase: f32,
) -> FallbackSpot {
    FallbackSpot {
        x,
        y,
        umbra,
        penumbra,
        stretch,
        angle,
        wobble,
        phase,
    }
}

/// Frowny face made of sunspots: two eyes, then five spots along a downturned
/// arc (higher in the middle, ends drooping) for the mouth. Kept in the upper
/// part of the disc, which the brass gears leave clear at 10:08 and other hours.
const FALLBACK_FACE: [FallbackSpot; 7] = [
    // Eyes.
    spot(-0.30, -0.32, 0.075, 0.125, 1.10, 0.3, 0.10, 0.0),
    spot(0.30, -0.32, 0.075, 0.125, 1.15, 2.6, 0.10, 1.7),
    // Mouth, left end to right end.
    spot(-0.42, 0.14, 0.050, 0.085, 1.20, 1.1, 0.12, 0.5),
    spot(-0.24, 0.02, 0.055, 0.092, 1.25, 0.4, 0.10, 2.2),
    spot(0.00, -0.03, 0.055, 0.092, 1.30, 0.0, 0.10, 3.9),
    spot(0.24, 0.02, 0.055, 0.092, 1.25, -0.4, 0.10, 5.1),
    spot(0.42, 0.14, 0.050, 0.085, 1.20, -1.1, 0.12, 1.1),
];

/// Brightness left inside a spot's umbra and in its penumbra.
const UMBRA_LEVEL: f32 = 0.45;
const PENUMBRA_LEVEL: f32 = 0.74;

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Brightness multiplier from the fallback face at `(nx, ny)`, 1 outside every spot.
fn fallback_face(nx: f32, ny: f32) -> f32 {
    let mut level = 1.0f32;
    for s in &FALLBACK_FACE {
        let dx = nx - s.x;
        let dy = ny - s.y;
        let (c, sn) = (s.angle.cos(), s.angle.sin());
        let u = (dx * c + dy * sn) / s.stretch;
        let v = -dx * sn + dy * c;
        let d = (u * u + v * v).sqrt();
        let theta = v.atan2(u);
        let outline = 1.0
            + s.wobble
                * (0.6 * (3.0 * theta + s.phase).cos() + 0.4 * (5.0 * theta - s.phase).sin());
        let d = d / outline;
        let spot = UMBRA_LEVEL
            + (PENUMBRA_LEVEL - UMBRA_LEVEL) * smoothstep(s.umbra * 0.85, s.umbra * 1.15, d)
            + (1.0 - PENUMBRA_LEVEL) * smoothstep(s.penumbra * 0.8, s.penumbra * 1.1, d);
        level = level.min(spot);
    }
    level
}

fn paint_drawn_sun(painter: &Painter, origin: Pos2, radius: f32) {
    paint_disc(
        painter,
        origin,
        radius,
        TextureId::default(),
        |nx, ny| {
            let t = (nx * nx + ny * ny).sqrt();
            let limb = 1.0 - 0.38 * t * t;
            let g = limb * fallback_face(nx, ny);
            Color32::from_rgb((255.0 * g) as u8, (148.0 * g) as u8, (32.0 * g) as u8)
        },
        |_, _| Pos2::ZERO,
    );
}

fn paint_moon_photo(painter: &Painter, ctx: &Context, origin: Pos2, radius: f32, phase: f64) {
    let image = moon_image();
    let color = egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.rgba);
    let texture = ctx.load_texture_cached(
        "clockface-moon",
        Id::unique("clockface-lro-moon"),
        color,
        TextureOptions::LINEAR,
    );
    paint_disc(
        painter,
        origin,
        radius,
        texture.id(),
        |nx, ny| {
            let lit = moon_illumination(nx, ny, phase);
            let gain = EARTHSHINE + (1.0 - EARTHSHINE) * lit;
            let g = (gain * 255.0).clamp(0.0, 255.0) as u8;
            Color32::from_rgb(g, g, g)
        },
        |nx, ny| Pos2::new(0.5 + nx * 0.47, 0.5 + ny * 0.47),
    );
}

fn paint_disc(
    painter: &Painter,
    origin: Pos2,
    radius: f32,
    texture: TextureId,
    tint: impl Fn(f32, f32) -> Color32,
    uv_at: impl Fn(f32, f32) -> Pos2,
) {
    if radius < 1.0 {
        return;
    }
    let rings = 28u32;
    let segs = 56u32;
    let mut mesh = if texture == TextureId::default() {
        Mesh::default()
    } else {
        Mesh::with_texture(texture)
    };
    let push = |mesh: &mut Mesh, nx: f32, ny: f32| {
        mesh.vertices.push(Vertex {
            pos: origin + Vec2::new(nx, ny) * radius,
            uv: uv_at(nx, ny),
            color: tint(nx, ny),
        });
    };
    for ring in 0..=rings {
        let t = ring as f32 / rings as f32;
        for seg in 0..=segs {
            let ang = seg as f32 / segs as f32 * std::f32::consts::TAU;
            push(&mut mesh, ang.cos() * t, ang.sin() * t);
        }
    }
    let stride = segs + 1;
    for ring in 0..rings {
        for seg in 0..segs {
            let a = ring * stride + seg;
            let b = a + 1;
            let c = a + stride;
            let d = c + 1;
            mesh.add_triangle(a, b, c);
            mesh.add_triangle(b, d, c);
        }
    }
    if mesh.indices.len() >= 3 {
        painter.add(egui::Shape::mesh(mesh));
    }
}

fn moon_image() -> &'static SunImage {
    static IMAGE: OnceLock<SunImage> = OnceLock::new();
    IMAGE.get_or_init(|| {
        sun_image::decode_png(MOON_PNG)
            .unwrap_or_else(|err| panic!("bundled LRO moon photograph failed to decode: {err}"))
    })
}
