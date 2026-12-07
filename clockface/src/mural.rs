//! Year and civil-day wheel art. The kiosk leaves those corners black; this module
//! still rasterizes the discs so the sampling tests can check the old layout.
//! On landscape screens the brass gear train at the bottom of this file is the
//! live year and day wheels (`paint_gears`).
//!
//! Each wheel is an SVG disc (`scenes/wheels/year.svg`, `scenes/wheels/day.svg`)
//! rasterized once and turned about the shaft. The dial covers the inside of the
//! disc. What remains in the window is the outer band, so the motifs in the SVG
//! sit between about 1.02 and 1.41 face radii. See the comment at the top of each SVG.

use std::sync::Mutex;

use egui::epaint::Vertex;
use egui::{Color32, Context, Id, Mesh, Painter, Pos2, Rect, TextureOptions};

use crate::layout::{SKY_WEDGE, YEAR_WEDGE};
use crate::roman::direction;

const YEAR_SVG: &str = include_str!("../scenes/wheels/year.svg");
const DAY_SVG: &str = include_str!("../scenes/wheels/day.svg");
const TEX_SIZE: u32 = 900;
/// Face radius where both wheel drawings are opaque. Inside this, the paint
/// is repeated so the dial edge covers art instead of the black ground.
const WHEEL_SOLID: f32 = 1.03;

#[allow(dead_code)]
pub fn paint(painter: &Painter, ctx: &Context, center: Pos2, radius: f32, year: f32, day: f32) {
    paint_wheel(
        painter,
        ctx,
        center,
        radius,
        YEAR_WEDGE,
        year,
        YEAR_SVG,
        "year-wheel",
    );
    paint_wheel(
        painter,
        ctx,
        center,
        radius,
        SKY_WEDGE,
        day,
        DAY_SVG,
        "day-wheel",
    );
}

#[allow(dead_code)]
fn paint_wheel(
    painter: &Painter,
    ctx: &Context,
    center: Pos2,
    radius: f32,
    wedge: (f32, f32),
    content: f32,
    svg: &str,
    name: &str,
) {
    let Some(rgba) = raster(svg) else {
        return;
    };
    let image =
        egui::ColorImage::from_rgba_premultiplied([TEX_SIZE as usize, TEX_SIZE as usize], &rgba);
    let texture = ctx.load_texture_cached(name, Id::unique(name), image, TextureOptions::LINEAR);
    let rect = window_rect(center, radius, wedge);
    let painter = painter.with_clip_rect(rect);
    let steps = 36u32;
    let mut mesh = Mesh::default();
    mesh.texture_id = texture.id();
    for iy in 0..=steps {
        for ix in 0..=steps {
            let p = Pos2::new(
                rect.left() + rect.width() * (ix as f32 / steps as f32),
                rect.top() + rect.height() * (iy as f32 / steps as f32),
            );
            let rel = (p - center) / radius.max(1.0);
            let dist = rel.length();
            let screen_deg = rel.x.atan2(-rel.y).to_degrees();
            let drawn = screen_deg + content * 360.0;
            // The wheel drawings start just outside the dial, so the black
            // ground showed as a ring between the cream and the sky. Sample
            // the first solid paint inward, under the dial, and the two meet.
            let (u, v) = uv_at(drawn, dist.max(WHEEL_SOLID));
            mesh.vertices.push(Vertex {
                pos: p,
                uv: Pos2::new(u, v),
                color: Color32::WHITE,
            });
        }
    }
    let stride = steps + 1;
    for iy in 0..steps {
        for ix in 0..steps {
            let a = iy * stride + ix;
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

/// Texture coordinate for a motif drawn at `drawn` degrees, `dist` face radii from the shaft.
/// The SVG maps face radius 1 to `1/√2` of the half-width, so the corner of the view is √2.
fn uv_at(drawn_deg: f32, dist: f32) -> (f32, f32) {
    let s = (dist / std::f32::consts::SQRT_2).clamp(0.0, 0.999);
    let dir = direction(drawn_deg);
    (0.5 + dir.x * s * 0.5, 0.5 + dir.y * s * 0.5)
}

#[allow(dead_code)]
fn window_rect(center: Pos2, radius: f32, wedge: (f32, f32)) -> Rect {
    let side = if wedge.0 >= 180.0 { -1.0 } else { 1.0 };
    let left = if side < 0.0 {
        center.x - radius
    } else {
        center.x
    };
    Rect::from_min_max(
        Pos2::new(left, center.y),
        Pos2::new(left + radius, center.y + radius),
    )
}

fn raster(svg: &str) -> Option<Vec<u8>> {
    static CACHE: Mutex<Vec<(u64, Vec<u8>)>> = Mutex::new(Vec::new());
    let hash = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        svg.hash(&mut hasher);
        hasher.finish()
    };
    if let Ok(guard) = CACHE.lock() {
        if let Some((_, hit)) = guard.iter().find(|(key, _)| *key == hash) {
            return Some(hit.clone());
        }
    }
    let options = usvg::Options::default();
    let tree = usvg::Tree::from_str(svg, &options).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(TEX_SIZE, TEX_SIZE)?;
    let size = tree.size();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(
            TEX_SIZE as f32 / size.width(),
            TEX_SIZE as f32 / size.height(),
        ),
        &mut pixmap.as_mut(),
    );
    let rgba = pixmap.take();
    if let Ok(mut guard) = CACHE.lock() {
        guard.push((hash, rgba.clone()));
    }
    Some(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn january_window_center_lands_on_the_winter_band() {
        // 15 Jan, not a leap year: the window center should sample the winter sector (~239°).
        let year = 14.0 / 365.0;
        let (u, v) = uv_at(225.0 + year * 360.0, 1.22);
        assert!((0.10..0.45).contains(&u), "u {u}");
        assert!((0.65..0.95).contains(&v), "v {v}");
    }

    #[test]
    fn mid_morning_lands_on_the_day_sector() {
        let day = (10.0 * 3600.0 + 8.0 * 60.0 + 37.0) / 86_400.0;
        let (u, v) = uv_at(135.0 + day * 360.0, 1.18);
        // Angle ~287° is left of center, a bit above the 9 o'clock line.
        assert!(u < 0.42, "u {u}");
        assert!((0.35..0.62).contains(&v), "v {v}");
    }

    #[test]
    fn wheels_are_not_a_flat_field() {
        let year = raster(YEAR_SVG).unwrap();
        let day = raster(DAY_SVG).unwrap();
        let at = |buf: &[u8], deg: f32, r: f32| {
            let (u, v) = uv_at(deg, r);
            let x = (u * TEX_SIZE as f32) as usize;
            let y = (v * TEX_SIZE as f32) as usize;
            let i = (y * TEX_SIZE as usize + x) * 4;
            [buf[i], buf[i + 1], buf[i + 2]]
        };
        let sky = at(&year, 239.0, 1.10);
        let tree = at(&year, 228.0, 1.20);
        let dist = |a: [u8; 3], b: [u8; 3]| {
            (a[0] as i32 - b[0] as i32).abs()
                + (a[1] as i32 - b[1] as i32).abs()
                + (a[2] as i32 - b[2] as i32).abs()
        };
        assert!(
            dist(sky, tree) > 80,
            "winter sky {sky:?} and tree {tree:?} should differ"
        );
        let noon = at(&day, 287.0, 1.14);
        let ground = at(&day, 300.0, 1.34);
        assert!(
            dist(noon, ground) > 80,
            "day sun {noon:?} and ground {ground:?} should differ"
        );
        assert!(
            noon[0] > 180 && noon[1] > 160,
            "sun should be bright, {noon:?}"
        );
    }
}

// ------------------------------------------------------------ brass gears
//
// Landscape middle layer (issue #76): a Black Forest style train of thin,
// polished brass wheels between the backdrop (or video) and the dial. Each
// wheel is an SVG generated here, rasterized once by resvg into a texture
// (cached), and drawn as one rotated, textured quad, so turning it costs
// four vertices and no SVG work per frame. The shading is a radial gradient
// about the wheel's own shaft, so the highlight bands stay put as it turns.
//
// The great wheel is concentric with the dial and turns once per year; only
// its rim and teeth show around the chrome. Under the dial the day wheel
// (48 teeth) turns once per day and drives a 16-tooth pinion and a 36-tooth
// wheel, with real meshing ratios (3:1 and 3:4).

/// Gears on unless `CLOCKFACE_GEARS` says no (`0`, `off`, `false`, `no`).
pub fn gears_enabled() -> bool {
    !matches!(
        std::env::var("CLOCKFACE_GEARS").unwrap_or_default().trim().to_ascii_lowercase().as_str(),
        "0" | "off" | "false" | "no"
    )
}

/// One wheel of the train.
#[derive(Clone, Copy, Debug)]
pub struct Gear {
    pub teeth: u32,
    pub spokes: u32,
    /// Pitch radius in face radii.
    pub pitch: f32,
    /// Rim width as a fraction of the pitch radius.
    pub rim: f32,
    /// Hub outer radius as a fraction of the pitch radius.
    pub hub: f32,
}

impl Gear {
    fn module(&self) -> f32 {
        2.0 * self.pitch / self.teeth as f32
    }
    /// Tip radius in face radii.
    pub fn tip(&self) -> f32 {
        self.pitch + self.module()
    }
}

/// Polished brass, dark to bright, sRGB.
const BRASS_DARK: &str = "#4a3209";
const BRASS_MID: &str = "#b98a2c";
const BRASS_LIGHT: &str = "#f1d78b";
const BRASS_SPEC: &str = "#fff3c6";

fn gear_svg(g: &Gear) -> String {
    use std::fmt::Write as _;
    // The view is 1000 units; the tips are at 480 so the outline fits.
    let tip = 480.0f32;
    let s = tip / g.tip();
    let rp = g.pitch * s;
    let m = g.module() * s;
    let r_tip = rp + m;
    let r_root = rp - 1.25 * m;
    let rim_in = (r_root - g.rim * rp).max(r_root * 0.3);
    let hub_out = g.hub * rp;
    let hub_in = hub_out * 0.45;
    let spoke_w = (0.055 * rp).max(m * 0.9);
    let n = g.teeth as usize;
    let pt = |r: f32, deg: f32| {
        let a = deg.to_radians();
        (500.0 + r * a.sin(), 500.0 - r * a.cos())
    };
    // Outer contour: trapezoid teeth with a little arc on the root and tip.
    let mut d = String::new();
    let pitch_deg = 360.0 / n as f32;
    for k in 0..n {
        let t = k as f32 * pitch_deg;
        let pts = [
            (r_root, t - 0.50 * pitch_deg),
            (r_root, t - 0.30 * pitch_deg),
            (r_tip, t - 0.14 * pitch_deg),
            (r_tip, t + 0.14 * pitch_deg),
            (r_root, t + 0.30 * pitch_deg),
        ];
        for (i, (r, a)) in pts.iter().enumerate() {
            let (x, y) = pt(*r, *a);
            let cmd = if k == 0 && i == 0 { 'M' } else { 'L' };
            let _ = write!(d, "{cmd}{x:.1},{y:.1} ");
        }
    }
    d.push('Z');
    // Cut out the middle (even-odd), then add the spokes and the hub.
    let circle = |r: f32| {
        format!(
            "M{:.1},500 a{r:.1},{r:.1} 0 1,0 {:.1},0 a{r:.1},{r:.1} 0 1,0 {:.1},0 Z",
            500.0 - r,
            2.0 * r,
            -2.0 * r
        )
    };
    let rim_path = format!("{d} {}", circle(rim_in));
    let hub_path = format!("{} {}", circle(hub_out), circle(hub_in));
    let mut spokes = String::new();
    for k in 0..g.spokes {
        let a = k as f32 * 360.0 / g.spokes as f32 + 0.5 * pitch_deg;
        let _ = write!(
            spokes,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"{:.1}\" transform=\"rotate({a:.2} 500 500)\"/>",
            500.0 - spoke_w * 0.5,
            500.0 - rim_in - 2.0,
            spoke_w,
            rim_in - hub_out + 4.0,
            spoke_w * 0.3
        );
    }
    // Radial shading about the shaft: a bright crown across the rim, the
    // spokes and the hub, dark at each edge, so it reads as turned metal.
    let o = |r: f32| (r / 500.0).clamp(0.0, 1.0);
    let rim_mid = 0.5 * (rim_in + r_root);
    let stops = [
        (o(hub_in), BRASS_DARK),
        (o(hub_in + (hub_out - hub_in) * 0.4), BRASS_SPEC),
        (o(hub_out), BRASS_MID),
        (o(hub_out + 4.0), BRASS_LIGHT),
        (o(rim_in - 4.0), BRASS_MID),
        (o(rim_in), BRASS_DARK),
        (o(rim_mid - (r_root - rim_in) * 0.15), BRASS_LIGHT),
        (o(rim_mid), BRASS_SPEC),
        (o(r_root), BRASS_MID),
        (o(r_tip), BRASS_DARK),
    ];
    let mut grad = String::new();
    let mut last = 0.0f32;
    for (off, color) in stops {
        let off = off.max(last);
        last = off;
        let _ = write!(grad, "<stop offset=\"{off:.4}\" stop-color=\"{color}\"/>");
    }
    let edge = (m * 0.10).clamp(1.5, 5.0);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1000 1000\">\
<defs><radialGradient id=\"b\" gradientUnits=\"userSpaceOnUse\" cx=\"500\" cy=\"500\" r=\"500\">{grad}</radialGradient></defs>\
<g fill=\"none\" stroke=\"#1e1204\" stroke-width=\"{w2:.1}\" stroke-linejoin=\"round\">\
<path d=\"{rim_path}\" fill-rule=\"evenodd\"/><path d=\"{hub_path}\" fill-rule=\"evenodd\"/><g>{spokes}</g></g>\
<g fill=\"url(#b)\"><path d=\"{rim_path}\" fill-rule=\"evenodd\"/><path d=\"{hub_path}\" fill-rule=\"evenodd\"/>{spokes}</g>\
<circle cx=\"500\" cy=\"500\" r=\"{hub_in:.1}\" fill=\"none\" stroke=\"{BRASS_SPEC}\" stroke-opacity=\"0.6\" stroke-width=\"{edge:.1}\"/>\
</svg>",
        w2 = edge * 2.2,
    )
}

fn gear_texture(ctx: &Context, g: &Gear, size: u32) -> Option<egui::TextureHandle> {
    let svg = gear_svg(g);
    let rgba = raster_sized(&svg, size)?;
    let name = format!("gear-{}-{}-{}-{size}", g.teeth, g.spokes, (g.pitch * 1000.0) as i32);
    let image = egui::ColorImage::from_rgba_premultiplied([size as usize, size as usize], &rgba);
    Some(ctx.load_texture_cached(&name, Id::unique(name.as_str()), image, TextureOptions::LINEAR))
}

/// One wheel as a rotated textured quad. `turn` is in degrees, clockwise.
/// A soft shadow (the same texture, black, offset down-right) goes under it.
fn paint_gear(
    painter: &Painter,
    ctx: &Context,
    center: Pos2,
    radius: f32,
    g: &Gear,
    turn: f32,
    size: u32,
) {
    let Some(texture) = gear_texture(ctx, g, size) else {
        return;
    };
    // Texture half-width in face radii: the tips are at 480/500 of it.
    let half = g.tip() * radius * 500.0 / 480.0;
    let a = turn.to_radians();
    let (sin, cos) = a.sin_cos();
    let quad = |c: Pos2, color: Color32| {
        let mut mesh = Mesh::with_texture(texture.id());
        for (dx, dy, u, v) in [(-1.0, -1.0, 0.0, 0.0), (1.0, -1.0, 1.0, 0.0), (1.0, 1.0, 1.0, 1.0), (-1.0, 1.0, 0.0, 1.0)] {
            let x = dx * half;
            let y = dy * half;
            let p = Pos2::new(c.x + x * cos - y * sin, c.y + x * sin + y * cos);
            mesh.vertices.push(Vertex { pos: p, uv: Pos2::new(u, v), color });
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(egui::Shape::mesh(mesh));
    };
    let lift = (0.012 * radius).clamp(2.0, 8.0);
    quad(center + egui::vec2(lift, lift * 1.4), Color32::from_black_alpha(120));
    quad(center, Color32::WHITE);
}

/// The great (year) wheel, concentric with the dial.
pub const YEAR_GEAR: Gear = Gear { teeth: 120, spokes: 6, pitch: 1.36, rim: 0.075, hub: 0.10 };
/// Under the dial: day wheel, pinion, and the third wheel.
pub const DAY_GEAR: Gear = Gear { teeth: 48, spokes: 5, pitch: 0.42, rim: 0.22, hub: 0.17 };
pub const PINION: Gear = Gear { teeth: 16, spokes: 3, pitch: 0.14, rim: 0.20, hub: 0.36 };
pub const THIRD_GEAR: Gear = Gear { teeth: 36, spokes: 4, pitch: 0.315, rim: 0.12, hub: 0.20 };

/// Where the day train sits, relative to the dial center, in face radii, and
/// each wheel's angle (degrees) for a day fraction. The pinion and the third
/// wheel are meshed with honest ratios and tooth phase.
pub fn train(day: f32) -> [(Gear, egui::Vec2, f32); 3] {
    let d = DAY_GEAR;
    let p = PINION;
    let t = THIRD_GEAR;
    let c1 = egui::vec2(-0.55, 1.70);
    let phi1: f32 = -20.0; // pinion direction from the day wheel, degrees from +x
    let phi2: f32 = 25.0; // third wheel direction from the pinion
    let dir = |deg: f32| egui::vec2(deg.to_radians().cos(), deg.to_radians().sin());
    let c2 = c1 + dir(phi1) * (d.pitch + p.pitch);
    let c3 = c2 + dir(phi2) * (p.pitch + t.pitch);
    let a1 = day * 360.0;
    // Contact line angle in the clockwise-from-12 convention.
    let clock = |deg: f32| deg + 90.0;
    let mesh = |a_in: f32, n_in: u32, n_out: u32, line: f32| {
        let l = clock(line);
        l + 180.0 - (n_in as f32 / n_out as f32) * (a_in - l) + 180.0 / n_out as f32
    };
    let a2 = mesh(a1, d.teeth, p.teeth, phi1);
    let a3 = mesh(a2, p.teeth, t.teeth, phi2);
    [(d, c1, a1), (p, c2, a2), (t, c3, a3)]
}

/// The brass train for the landscape window: the year wheel behind the dial,
/// and the day train under it. Drawn before the dial and the boards.
pub fn paint_gears(painter: &Painter, ctx: &Context, center: Pos2, radius: f32, year: f32, day: f32) {
    paint_gear(painter, ctx, center, radius, &YEAR_GEAR, year * 360.0, 1024);
    engrave_ring(painter, center, radius, &YEAR_GEAR, 1.248, year * 360.0, 0.0, &YEAR_MARKS);
    let train = train(day);
    for (g, at, turn) in train {
        paint_gear(painter, ctx, center + at * radius, radius, &g, turn, 512);
    }
    let (d, at, turn) = train[0];
    let day_center = center + at * radius;
    engrave_ring(painter, day_center, radius, &d, 0.0, turn, 180.0, &DAY_MARKS);
    // The index marks: "now" on each wheel. Top of the year wheel; the day
    // wheel reads at its bottom, where a pointer stands on the stage.
    let year_tip = center.y - YEAR_GEAR.tip() * radius;
    paint_index(painter, Pos2::new(center.x, year_tip + 0.07 * radius), radius, true);
    let day_tip = day_center.y + d.tip() * radius;
    paint_index(painter, Pos2::new(day_center.x, day_tip - 0.085 * radius), radius, false);
}

/// Labels on a wheel: (name, the fraction of the turn when it should sit
/// under the index). The year wheel turns once per year with Jan 1 at 0;
/// the season names are centered on each season (northern hemisphere), with
/// a tick at each solstice and equinox.
const YEAR_MARKS: [(&str, f32, f32); 4] = [
    ("WINTER", 0.093, 0.970),
    ("SPRING", 0.340, 0.214),
    ("SUMMER", 0.597, 0.470),
    ("AUTUMN", 0.848, 0.725),
];
/// The day wheel turns once per day with midnight at 0; ticks at 3, 9, 15 and 21 h.
const DAY_MARKS: [(&str, f32, f32); 4] = [
    ("NIGHT", 0.0, 0.875),
    ("DAWN", 0.25, 0.125),
    ("DAY", 0.5, 0.375),
    ("DUSK", 0.75, 0.625),
];

/// Engraved labels and ticks on a wheel's rim. A label at fraction `f` is cut
/// at wheel angle `index - f*360`, so it comes under the fixed index (screen
/// angle `index`, clockwise from 12) when the turn is `f*360`. `min_r` keeps the
/// text clear of anything drawn over the inner rim (the dial's trough).
fn engrave_ring(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    g: &Gear,
    min_r: f32,
    turn: f32,
    index: f32,
    marks: &[(&str, f32, f32)],
) {
    let m = g.module();
    let root = g.pitch - 1.25 * m;
    let rim_in = (root - g.rim * g.pitch).max(min_r);
    let mid = 0.5 * (rim_in + root) * radius;
    let band = (root - rim_in) * radius;
    let size = (band * 0.62).clamp(7.0, 22.0);
    let font = egui::FontId::new(size, egui::FontFamily::Name("serif".into()));
    let dark = Color32::from_rgb(58, 36, 6);
    let light = Color32::from_rgba_unmultiplied(255, 240, 190, 150);
    let at = |deg: f32, r: f32| {
        let a = deg.to_radians();
        center + egui::vec2(a.sin(), -a.cos()) * r
    };
    for &(name, f, tick) in marks {
        // Tick between two labels: a short engraved line across the band.
        let ta = turn + index - tick * 360.0;
        let (p0, p1) = (at(ta, mid - band * 0.42), at(ta, mid + band * 0.42));
        painter.line_segment([p0 + egui::vec2(0.8, 0.8), p1 + egui::vec2(0.8, 0.8)], egui::Stroke::new(1.0, light));
        painter.line_segment([p0, p1], egui::Stroke::new(1.4, dark));
        let a = turn + index - f * 360.0;
        let screen = a.rem_euclid(360.0);
        // Tangent text, flipped on the lower half so it never reads upside down.
        let flip = screen > 90.0 && screen < 270.0;
        let rot = if flip { screen + 180.0 } else { screen }.to_radians();
        let galley = painter.layout_no_wrap(name.to_owned(), font.clone(), dark);
        let half = galley.size() * 0.5;
        let (s, c) = rot.sin_cos();
        let offset = egui::vec2(half.x * c - half.y * s, half.x * s + half.y * c);
        let p = at(a, mid) - offset;
        painter.add(egui::epaint::TextShape::new(p + egui::vec2(0.9, 0.9), galley.clone(), light).with_override_text_color(light).with_angle(rot));
        painter.add(egui::epaint::TextShape::new(p, galley, dark).with_angle(rot));
    }
}

/// A small brass index pointer whose tip is at `tip`, pointing down (`down`) or up.
fn paint_index(painter: &Painter, tip: Pos2, radius: f32, down: bool) {
    let h = (0.075 * radius).clamp(9.0, 26.0);
    let w = h * 0.55;
    let s = if down { -1.0 } else { 1.0 };
    let pts = vec![tip, Pos2::new(tip.x - w, tip.y + s * h), Pos2::new(tip.x + w, tip.y + s * h)];
    let shadow: Vec<Pos2> = pts.iter().map(|p| *p + egui::vec2(1.5, 2.0)).collect();
    painter.add(egui::Shape::convex_polygon(shadow, Color32::from_black_alpha(140), egui::Stroke::NONE));
    painter.add(egui::Shape::convex_polygon(pts, Color32::from_rgb(241, 215, 139), egui::Stroke::new(1.2, Color32::from_rgb(30, 18, 4))));
    painter.circle_filled(Pos2::new(tip.x, tip.y + s * h), w * 0.45, Color32::from_rgb(185, 138, 44));
}

fn raster_sized(svg: &str, size: u32) -> Option<Vec<u8>> {
    static CACHE: Mutex<Vec<(u64, Vec<u8>)>> = Mutex::new(Vec::new());
    let hash = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        svg.hash(&mut hasher);
        size.hash(&mut hasher);
        hasher.finish()
    };
    if let Ok(guard) = CACHE.lock() {
        if let Some((_, hit)) = guard.iter().find(|(key, _)| *key == hash) {
            return Some(hit.clone());
        }
    }
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size)?;
    let s = tree.size();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(size as f32 / s.width(), size as f32 / s.height()),
        &mut pixmap.as_mut(),
    );
    let rgba = pixmap.take();
    if let Ok(mut guard) = CACHE.lock() {
        guard.push((hash, rgba.clone()));
    }
    Some(rgba)
}

#[cfg(test)]
mod gear_tests {
    use super::*;

    #[test]
    fn gears_are_see_through_brass() {
        for g in [YEAR_GEAR, DAY_GEAR, PINION, THIRD_GEAR] {
            let size = 256u32;
            let rgba = raster_sized(&gear_svg(&g), size).expect("gear rasterizes");
            let at = |x: u32, y: u32| &rgba[((y * size + x) * 4) as usize..((y * size + x) * 4 + 4) as usize];
            let c = size / 2;
            // Center hole and the gaps between spokes are clear.
            assert_eq!(at(c, c)[3], 0, "{g:?} hub hole");
            let open = (0..size).filter(|&x| at(x, c / 2 + c / 4)[3] == 0).count();
            assert!(open > size as usize / 4, "{g:?} should be mostly open, {open}");
            // Somewhere on the rim is opaque brass (red > blue).
            let lit = (0..size).filter(|&y| { let p = at(c, y); p[3] > 200 && p[0] > p[2] + 40 }).count();
            assert!(lit > 0, "{g:?} rim is brass");
        }
    }

    #[test]
    fn the_day_train_meshes_without_overlap() {
        let [(d, c1, _), (p, c2, _), (t, c3, _)] = train(0.3);
        assert!(((c2 - c1).length() - (d.pitch + p.pitch)).abs() < 1e-4);
        assert!(((c3 - c2).length() - (p.pitch + t.pitch)).abs() < 1e-4);
        // The day wheel and the third wheel do not touch.
        assert!((c3 - c1).length() > d.tip() + t.tip());
        // Ratios: the pinion turns 3x the day wheel, the third wheel 4/3x.
        let [(_, _, a1), (_, _, a2), (_, _, a3)] = train(0.0);
        let [(_, _, b1), (_, _, b2), (_, _, b3)] = train(0.01);
        assert!(((b2 - a2) / (b1 - a1) + 3.0).abs() < 1e-3);
        assert!(((b3 - a3) / (b1 - a1) - 48.0 / 36.0).abs() < 1e-3);
    }
}
