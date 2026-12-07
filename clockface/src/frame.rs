//! Scene backdrop and brass window frame for wide screens (issue: window frame).
//!
//! The kiosk column (dial, boards, status bar) is portrait. On a landscape
//! screen such as the Samsung TV (1920x1080) the column is centered and the
//! sides are plain black. This module fills that black with a backdrop image
//! and draws a thin brass window frame in it:
//!
//! * four L-shaped brass strips, one in each screen corner;
//! * a small fleur-de-lis at the inside of each corner;
//! * a curling vine between the strips, along the side edges and, shorter,
//!   along the top and bottom edges.
//!
//! Nothing is drawn inside the column, and every ornament stays at least
//! [`KEEP_OUT`] pixels (at 1080 p) away from it, so the dial does not move and
//! the status bar stays clear. A screen that is not wide enough (the Pi's own
//! portrait monitor) gets no frame and no backdrop at all: [`Geometry::new`]
//! returns `None`.
//!
//! Toggles (read from the environment, so one systemd drop-in covers the
//! kiosk and the API plate):
//!
//! * `CLOCKFACE_FRAME=0` (or `off`, `false`, `no`) turns the frame and the
//!   backdrop off.
//! * `CLOCKFACE_BACKGROUND=/path/to/image.png` picks the backdrop (PNG).
//!   `none` or an empty value means no backdrop. The default path is
//!   [`DEFAULT_BACKGROUND`]. The image is a runtime asset, never part of the
//!   repository.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use egui::{Color32, Id, Mesh, Painter, Pos2, Rect, Shape, Stroke, TextureOptions, Vec2};

use crate::layout::KioskLayout;
use crate::sun_image::{decode_png, SunImage};

/// Where the backdrop is looked up when `CLOCKFACE_BACKGROUND` is not set.
pub const DEFAULT_BACKGROUND: &str = "/usr/local/share/clockface/timewarp-background.png";

/// Space kept between any ornament and the column, in pixels at 1080 p.
pub const KEEP_OUT: f32 = 28.0;
/// Each side needs at least this much room (pixels at 1080 p) or no frame is drawn.
const MIN_SIDE: f32 = 150.0;

/// Frame on or off. On unless `CLOCKFACE_FRAME` says no.
pub fn enabled() -> bool {
    !matches!(
        std::env::var("CLOCKFACE_FRAME")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "0" | "off" | "false" | "no"
    )
}

/// Backdrop file, or `None` when it is turned off.
pub fn background_path() -> Option<PathBuf> {
    match std::env::var("CLOCKFACE_BACKGROUND") {
        Ok(value) => {
            let value = value.trim();
            if value.is_empty() || value.eq_ignore_ascii_case("none") || value == "off" {
                None
            } else {
                Some(PathBuf::from(value))
            }
        }
        Err(_) => Some(PathBuf::from(DEFAULT_BACKGROUND)),
    }
}

/// The two side bands that are free for ornament, and the pixel unit (1.0 at 1080 p).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub left: Rect,
    pub right: Rect,
    pub unit: f32,
    /// Landscape stage layout: one continuous brass rail and ivy vine along
    /// the whole bottom edge, joining the two bottom corner pieces.
    pub ivy: bool,
}

impl Geometry {
    /// Bands to the left and right of the column. `None` when either is too narrow.
    pub fn new(screen: Rect, column_left: f32, column_right: f32) -> Option<Self> {
        let unit = (screen.height() / 1080.0).clamp(0.35, 4.0);
        let gap = KEEP_OUT * unit;
        let left_edge = column_left - gap;
        let right_edge = column_right + gap;
        if left_edge - screen.left() < MIN_SIDE * unit || screen.right() - right_edge < MIN_SIDE * unit
        {
            return None;
        }
        Some(Self {
            left: Rect::from_min_max(screen.min, Pos2::new(left_edge, screen.bottom())),
            right: Rect::from_min_max(Pos2::new(right_edge, screen.top()), screen.max),
            unit,
            ivy: false,
        })
    }

    pub fn for_layout(screen: Rect, layout: &KioskLayout) -> Option<Self> {
        if let (Some(window), Some(_)) = (layout.window, layout.stage) {
            // Landscape: the bands are everything beside the window.
            let unit = (screen.height() / 1080.0).clamp(0.35, 4.0);
            let gap = KEEP_OUT * unit;
            return Self::new(screen, window.left() + gap, window.right() - gap).map(|g| Self { ivy: true, ..g });
        }
        let left = layout.status.left().min(layout.center.x - crate::gauges::TROUGH_OUT * layout.radius);
        let right = layout.status.right().max(layout.center.x + crate::gauges::TROUGH_OUT * layout.radius);
        Self::new(screen, left, right)
    }
}

/// Backdrop and frame, drawn first (on the black fill), before the column.
pub fn paint_backdrop(painter: &Painter, screen: Rect, layout: &KioskLayout) {
    if !enabled() {
        return;
    }
    let Some(geo) = Geometry::for_layout(screen, layout) else {
        return;
    };
    if let Some(image) = load_background() {
        paint_image_cover(painter, screen, &image);
    }
    paint_frame(painter, &geo);
    if geo.ivy {
        paint_bottom_ivy(painter, &geo);
    }
}

/// The backdrop image alone (no frame), for the layer under the TV's video
/// window. Nothing when the frame or the backdrop is off.
pub fn paint_backdrop_image(painter: &Painter, screen: Rect) {
    if !enabled() {
        return;
    }
    if let Some(image) = load_background() {
        paint_image_cover(painter, screen, &image);
    }
}

/// The stage ledge (issue #86): a brass top face catching the light, a
/// darker front face, and a soft shadow under it. A few meshes, no texture.
pub fn paint_stage(painter: &Painter, rect: Rect) {
    let h = rect.height();
    let top_h = (h * 0.32).max(3.0);
    for (grow, alpha) in [(6.0f32, 30u8), (3.5, 50), (1.5, 80)] {
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(rect.left() + 2.0, rect.top() + 3.0),
                Pos2::new(rect.right() + grow * 0.5, rect.bottom() + grow),
            ),
            grow,
            Color32::from_black_alpha(alpha),
        );
    }
    let flat = Map { origin: Pos2::ZERO, sx: 1.0, sy: 1.0 };
    // Top face: brass across its depth, bright crown toward the front edge.
    gradient_quad(painter, &flat, (rect.left(), rect.top(), rect.right(), rect.top() + top_h), false, |f| {
        brass(0.15 + 0.7 * f)
    });
    // Front face: darker brass, lit at the top lip, falling to brown.
    gradient_quad(painter, &flat, (rect.left(), rect.top() + top_h, rect.right(), rect.bottom()), false, |f| {
        let c = brass(0.55 + 0.45 * f);
        let k = 0.85 - 0.35 * f;
        Color32::from_rgb((c.r() as f32 * k) as u8, (c.g() as f32 * k) as u8, (c.b() as f32 * k) as u8)
    });
    let line = |y: f32, color: Color32, w: f32| {
        painter.add(Shape::line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], Stroke::new(w, color)));
    };
    line(rect.top() + 0.5, Color32::from_rgba_unmultiplied(0x20, 0x12, 0x05, 220), 1.0);
    line(rect.top() + top_h, Color32::from_rgba_unmultiplied(0xff, 0xec, 0xb4, 170), 1.0);
    line(rect.bottom() - 0.5, Color32::from_rgba_unmultiplied(0x10, 0x08, 0x02, 230), 1.2);
    // End caps.
    for x in [rect.left(), rect.right()] {
        painter.add(Shape::line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.2, Color32::from_rgba_unmultiplied(0x20, 0x12, 0x05, 220))));
    }
}

// ---------------------------------------------------------------- backdrop

struct Cached {
    path: PathBuf,
    modified: Option<SystemTime>,
    image: Option<Arc<SunImage>>,
}

static BACKGROUND: Mutex<Option<Cached>> = Mutex::new(None);

fn load_background() -> Option<Arc<SunImage>> {
    let path = background_path()?;
    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let mut guard = BACKGROUND.lock().ok()?;
    if let Some(cached) = guard.as_ref() {
        if cached.path == path && cached.modified == modified {
            return cached.image.clone();
        }
    }
    let image = modified.and_then(|_| {
        let bytes = std::fs::read(&path).ok()?;
        match decode_png(&bytes) {
            Ok(mut image) => {
                image.stamp = modified
                    .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(1);
                Some(Arc::new(image))
            }
            Err(err) => {
                eprintln!("clockface: backdrop {}: {err}", path.display());
                None
            }
        }
    });
    *guard = Some(Cached {
        path,
        modified,
        image: image.clone(),
    });
    image
}

/// Scale to cover the screen, centered, a little darker so the column reads.
fn paint_image_cover(painter: &Painter, screen: Rect, image: &SunImage) {
    let color = egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.rgba);
    let texture = painter.ctx().load_texture_cached(
        "clockface-backdrop",
        Id::unique(("clockface-backdrop", image.stamp)),
        color,
        TextureOptions::LINEAR,
    );
    let image_aspect = image.width as f32 / image.height.max(1) as f32;
    let screen_aspect = screen.width() / screen.height().max(1.0);
    let (u, v) = if image_aspect > screen_aspect {
        (screen_aspect / image_aspect, 1.0)
    } else {
        (1.0, image_aspect / screen_aspect)
    };
    let uv = Rect::from_min_max(
        Pos2::new(0.5 - u * 0.5, 0.5 - v * 0.5),
        Pos2::new(0.5 + u * 0.5, 0.5 + v * 0.5),
    );
    painter.image(texture.id(), screen, uv, Color32::from_gray(205));
}

// ------------------------------------------------------------------- frame

/// Brass across a strip or tube. `cross` is 0 on one edge, 1 on the other;
/// the crown is a bright ridge just off center, the lower edge is brown.
pub(crate) fn brass(cross: f32) -> Color32 {
    let c = cross.clamp(0.0, 1.0);
    let crown = (1.0 - ((c - 0.38) / 0.62).powi(2)).max(0.0);
    let edge = (1.0 - (2.0 * c - 1.0).abs()).max(0.0).sqrt();
    let lit = 0.30 + 0.70 * edge;
    let shine = crown.powf(4.0);
    let r = (0.62 * lit + 0.38 * shine).min(1.0);
    let g = (0.40 * lit + 0.34 * shine).min(1.0);
    let b = (0.13 * lit + 0.16 * shine).min(1.0);
    let enc = |x: f32| (x.powf(1.0 / 1.9) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(enc(r), enc(g), enc(b))
}

const DARK: Color32 = Color32::from_rgb(0x2c, 0x1b, 0x0a);
const MID: Color32 = Color32::from_rgb(0xb4, 0x86, 0x3a);
const LIGHT: Color32 = Color32::from_rgb(0xea, 0xd0, 0x8a);

/// Maps coordinates local to one corner (origin at the screen corner, +x and
/// +y pointing into the screen) to screen pixels.
#[derive(Clone, Copy)]
struct Map {
    origin: Pos2,
    sx: f32,
    sy: f32,
}

impl Map {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.origin.x + self.sx * x, self.origin.y + self.sy * y)
    }
    fn p(&self, v: Pos2) -> Pos2 {
        self.at(v.x, v.y)
    }
}

fn paint_frame(painter: &Painter, geo: &Geometry) {
    let u = geo.unit;
    let corners = [
        (geo.left, false, false),
        (geo.left, false, true),
        (geo.right, true, false),
        (geo.right, true, true),
    ];
    // Shadow pass first, so the strips of one corner never shadow the ornament of another.
    for pass in 0..2 {
        for (band, right, bottom) in corners {
            let map = Map {
                origin: Pos2::new(
                    if right { band.right() } else { band.left() },
                    if bottom { band.bottom() } else { band.top() },
                ),
                sx: if right { -1.0 } else { 1.0 },
                sy: if bottom { -1.0 } else { 1.0 },
            };
            let arm_w = (band.width() * 0.44).max(60.0 * u);
            let arm_h = (band.height() * 0.24).max(80.0 * u);
            if pass == 0 {
                paint_strip_shadow(painter, &map, u, arm_w, arm_h);
            } else {
                paint_strip(painter, &map, u, arm_w, arm_h);
                paint_fleur(painter, &map, u);
            }
        }
    }
    // Vines between the strips.
    for (band, right) in [(geo.left, false), (geo.right, true)] {
        let origin_x = if right { band.right() } else { band.left() };
        let sx = if right { -1.0 } else { 1.0 };
        let arm_w = (band.width() * 0.44).max(60.0 * u);
        let arm_h = (band.height() * 0.24).max(80.0 * u);
        let m = 16.0 * u;
        let t = 7.0 * u;
        // Down the side edge, between the two vertical strips.
        let top = Map { origin: Pos2::new(origin_x, band.top()), sx, sy: 1.0 };
        let y0 = m + arm_h + 34.0 * u;
        let y1 = band.height() - (m + arm_h + 34.0 * u);
        if y1 - y0 > 120.0 * u {
            paint_vine(
                painter,
                &top,
                u,
                Pos2::new(m + t + 24.0 * u, y0),
                Vec2::new(0.0, 1.0),
                y1 - y0,
                11.0 * u,
            );
        }
        // Along the top and bottom edges, from the end of each strip toward the column.
        let x0 = m + arm_w + 30.0 * u;
        let x1 = band.width() - 18.0 * u;
        if x1 - x0 > 70.0 * u {
            let edges: &[bool] = if geo.ivy { &[false] } else { &[false, true] };
            for &bottom in edges {
                let map = Map {
                    origin: Pos2::new(origin_x, if bottom { band.bottom() } else { band.top() }),
                    sx,
                    sy: if bottom { -1.0 } else { 1.0 },
                };
                paint_vine(
                    painter,
                    &map,
                    u,
                    Pos2::new(x0, m + t * 0.5 + 8.0 * u),
                    Vec2::new(1.0, 0.0),
                    x1 - x0,
                    5.5 * u,
                );
            }
        }
    }
}

/// The bottom ivy strip: a brass rail joining the two bottom corner arms and
/// one vine running the full width above it, the same brass as the frame.
fn paint_bottom_ivy(painter: &Painter, geo: &Geometry) {
    let u = geo.unit;
    let m = 16.0 * u;
    let t = 7.0 * u;
    let left = geo.left.left();
    let right = geo.right.right();
    let bottom = geo.left.bottom();
    let arm_w = (geo.left.width() * 0.44).max(60.0 * u);
    let map = Map { origin: Pos2::new(left, bottom), sx: 1.0, sy: -1.0 };
    let width = right - left;
    // Rail between the corner arms (they overlap it a little, so the joint is hidden).
    let (x0, x1) = (m + arm_w - 6.0 * u, width - m - arm_w + 6.0 * u);
    for (grow, alpha) in [(4.0 * u, 26u8), (2.5 * u, 40), (1.2 * u, 64)] {
        let d = 2.0 * u;
        gradient_quad(painter, &map, (x0, m - grow - d, x1, m + t + grow - d), false, |_| Color32::from_black_alpha(alpha));
    }
    gradient_quad(painter, &map, (x0, m, x1, m + t), false, brass);
    let line = |a: Pos2, b: Pos2, color: Color32, w: f32| {
        painter.add(Shape::line_segment([map.p(a), map.p(b)], Stroke::new(w, color)));
    };
    let o = 0.5 * u.max(1.0);
    line(Pos2::new(x0, m - o), Pos2::new(x1, m - o), Color32::from_rgba_unmultiplied(0x20, 0x12, 0x05, 230), 1.2);
    line(Pos2::new(x0, m + t + o), Pos2::new(x1, m + t + o), Color32::from_rgba_unmultiplied(0x10, 0x08, 0x02, 150), 1.4);
    line(Pos2::new(x0, m + t * 0.62), Pos2::new(x1, m + t * 0.62), Color32::from_rgba_unmultiplied(0xff, 0xea, 0xb0, 150), 0.9);
    // Ivy above the rail, corner fleur to corner fleur.
    let start = 110.0 * u;
    paint_vine(painter, &map, u, Pos2::new(start, m + t + 13.0 * u), Vec2::new(1.0, 0.0), width - 2.0 * start, 8.0 * u);
}

/// Mesh quad strip between two rails, colored across by `color_at(0..1)`.
fn gradient_quad(
    painter: &Painter,
    map: &Map,
    (x0, y0, x1, y1): (f32, f32, f32, f32),
    across_x: bool,
    color_at: impl Fn(f32) -> Color32,
) {
    const STEPS: usize = 8;
    let mut mesh = Mesh::default();
    for i in 0..=STEPS {
        let f = i as f32 / STEPS as f32;
        let c = color_at(f);
        let (a, b) = if across_x {
            let x = x0 + (x1 - x0) * f;
            (map.at(x, y0), map.at(x, y1))
        } else {
            let y = y0 + (y1 - y0) * f;
            (map.at(x0, y), map.at(x1, y))
        };
        mesh.colored_vertex(a, c);
        mesh.colored_vertex(b, c);
    }
    for i in 0..STEPS as u32 {
        let k = i * 2;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    painter.add(Shape::mesh(mesh));
}

fn paint_strip_shadow(painter: &Painter, map: &Map, u: f32, arm_w: f32, arm_h: f32) {
    let m = 16.0 * u;
    let t = 7.0 * u;
    for (grow, alpha) in [(4.0 * u, 26u8), (2.5 * u, 40), (1.2 * u, 64)] {
        let shade = Color32::from_black_alpha(alpha);
        let d = 2.0 * u;
        let h = (m - grow + d, m - grow + d, m + arm_w + grow + d, m + t + grow + d);
        let v = (m - grow + d, m + t + d, m + t + grow + d, m + arm_h + grow + d);
        gradient_quad(painter, map, h, false, |_| shade);
        gradient_quad(painter, map, v, true, |_| shade);
    }
}

fn paint_strip(painter: &Painter, map: &Map, u: f32, arm_w: f32, arm_h: f32) {
    let m = 16.0 * u;
    let t = 7.0 * u;
    // Horizontal arm, then the vertical arm below it. The vertical arm is
    // painted across x, so its crown matches the horizontal one at the joint.
    gradient_quad(painter, map, (m, m, m + arm_w, m + t), false, brass);
    gradient_quad(painter, map, (m, m + t, m + t, m + arm_h), true, brass);
    // Bevel: a dark line just outside, a light line on the lit edge and a
    // dark ledge line just inside, so the strip stands off the picture.
    let line = |a: Pos2, b: Pos2, color: Color32, w: f32| {
        painter.add(Shape::line_segment([map.p(a), map.p(b)], Stroke::new(w, color)));
    };
    let o = 0.5 * u.max(1.0);
    let edge_dark = Color32::from_rgba_unmultiplied(0x20, 0x12, 0x05, 230);
    let ledge = Color32::from_rgba_unmultiplied(0x10, 0x08, 0x02, 150);
    let glint = Color32::from_rgba_unmultiplied(0xff, 0xea, 0xb0, 150);
    // outer edges (toward the screen edge)
    line(Pos2::new(m, m - o), Pos2::new(m + arm_w, m - o), edge_dark, 1.2);
    line(Pos2::new(m - o, m), Pos2::new(m - o, m + arm_h), edge_dark, 1.2);
    // inner edges (toward the picture)
    line(Pos2::new(m + t + o, m + t + o), Pos2::new(m + arm_w, m + t + o), ledge, 1.4);
    line(Pos2::new(m + t + o, m + t + o), Pos2::new(m + t + o, m + arm_h), ledge, 1.4);
    // lit hairline along each crown
    line(Pos2::new(m + 3.0 * u, m + t * 0.38), Pos2::new(m + arm_w - 3.0 * u, m + t * 0.38), glint, 0.9);
    line(Pos2::new(m + t * 0.38, m + t + 2.0 * u), Pos2::new(m + t * 0.38, m + arm_h - 3.0 * u), glint, 0.9);
    // rivets along both arms, and caps at the free ends
    let rivet = |x: f32, y: f32| {
        let c = map.at(x, y);
        painter.circle_filled(c + Vec2::new(0.8, 0.9) * u, 2.1 * u, Color32::from_black_alpha(110));
        painter.circle_filled(c, 2.0 * u, DARK);
        painter.circle_filled(c, 1.55 * u, MID);
        painter.circle_filled(c + Vec2::new(-0.45, -0.45) * u, 0.7 * u, LIGHT);
    };
    let cy = m + t * 0.5;
    let mut x = m + 60.0 * u;
    while x < m + arm_w - 14.0 * u {
        rivet(x, cy);
        x += 62.0 * u;
    }
    let mut y = m + 60.0 * u;
    while y < m + arm_h - 14.0 * u {
        rivet(cy, y);
        y += 62.0 * u;
    }
    rivet(m + arm_w - 4.0 * u, cy);
    rivet(cy, m + arm_h - 4.0 * u);
}

// ----------------------------------------------------------- triangle strips

/// Ribbon along `pts` with half-width `w(t)`, t in 0..1 along the line.
fn ribbon(painter: &Painter, pts: &[Pos2], w: impl Fn(f32) -> f32, color_at: impl Fn(f32, f32) -> Color32) {
    if pts.len() < 2 {
        return;
    }
    let n = pts.len();
    let mut mesh = Mesh::default();
    for i in 0..n {
        let t = i as f32 / (n - 1) as f32;
        let prev = pts[i.saturating_sub(1)];
        let next = pts[(i + 1).min(n - 1)];
        let dir = (next - prev).normalized();
        let normal = Vec2::new(-dir.y, dir.x);
        let half = w(t);
        mesh.colored_vertex(pts[i] + normal * half, color_at(t, 0.0));
        mesh.colored_vertex(pts[i] - normal * half, color_at(t, 1.0));
    }
    for i in 0..(n as u32 - 1) {
        let k = i * 2;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    painter.add(Shape::mesh(mesh));
}

fn bezier(a: Pos2, c: Pos2, b: Pos2, n: usize) -> Vec<Pos2> {
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let s = 1.0 - t;
            Pos2::new(
                s * s * a.x + 2.0 * s * t * c.x + t * t * b.x,
                s * s * a.y + 2.0 * s * t * c.y + t * t * b.y,
            )
        })
        .collect()
}

// -------------------------------------------------------------------- fleur

/// Chaikin corner cutting: a smooth curve through a few control points.
fn smooth(points: &[Pos2], rounds: usize) -> Vec<Pos2> {
    let mut pts = points.to_vec();
    for _ in 0..rounds {
        let mut next = Vec::with_capacity(pts.len() * 2);
        next.push(pts[0]);
        for w in pts.windows(2) {
            next.push(w[0] + (w[1] - w[0]) * 0.25);
            next.push(w[0] + (w[1] - w[0]) * 0.75);
        }
        next.push(*pts.last().unwrap());
        pts = next;
    }
    pts
}

/// A small fleur-de-lis inside the corner, pointing toward the middle of the screen.
fn paint_fleur(painter: &Painter, map: &Map, u: f32) {
    let m = 16.0 * u;
    let t = 7.0 * u;
    let size = 66.0 * u;
    let at = m + t + 10.0 * u + size * 0.36;
    let base = Pos2::new(at, at);
    let axis = Vec2::new(0.7071, 0.7071);
    let perp = Vec2::new(-0.7071, 0.7071);
    // a: along the axis in units of size (0 = the band), b: across.
    let place = |a: f32, b: f32| -> Pos2 { map.p(base + axis * (a * size) + perp * (b * size)) };
    let path = |pts: &[(f32, f32)]| -> Vec<Pos2> {
        let raw: Vec<Pos2> = pts.iter().map(|&(a, b)| place(a, b)).collect();
        smooth(&raw, 4)
    };
    let half = |peak: f32, skew: f32| {
        move |t: f32| {
            let s = (std::f32::consts::PI * t.powf(skew)).sin().max(0.0);
            peak * size * s.powf(0.85)
        }
    };
    let fill = |_t: f32, side: f32| -> Color32 { brass(0.10 + 0.80 * side) };
    let shine = |_t: f32, side: f32| -> Color32 {
        let c = brass(0.30 + 0.1 * side);
        Color32::from_rgb(c.r().saturating_add(46), c.g().saturating_add(40), c.b().saturating_add(26))
    };

    // Center petal: a pointed lens up the axis.
    let centre = path(&[(0.03, 0.0), (0.22, 0.0), (0.44, 0.0), (0.66, 0.0)]);
    // Side petals: out, up and over, tip curling back down.
    let left = path(&[(0.0, -0.06), (0.10, -0.13), (0.24, -0.22), (0.33, -0.32), (0.30, -0.41), (0.21, -0.40)]);
    let right = path(&[(0.0, 0.06), (0.10, 0.13), (0.24, 0.22), (0.33, 0.32), (0.30, 0.41), (0.21, 0.40)]);
    // Tail below the band.
    let tail = path(&[(-0.06, 0.0), (-0.18, 0.0), (-0.30, 0.0)]);

    let shadow_off = Vec2::new(1.6, 1.8) * u;
    let shadow = Color32::from_black_alpha(95);
    let petals = [
        (&left, half(0.098, 0.85), 0.098),
        (&right, half(0.098, 0.85), 0.098),
        (&centre, half(0.10, 0.7), 0.10),
    ];
    for (pts, w, _) in &petals {
        let moved: Vec<Pos2> = pts.iter().map(|p| *p + shadow_off).collect();
        ribbon(painter, &moved, |t| w(t) + 1.0, |_, _| shadow);
    }
    let tail_w = move |t: f32| size * 0.05 * (1.0 - t).powf(0.8) + 0.3;
    ribbon(painter, &tail, move |t| tail_w(t) + 1.0, |_, _| DARK);
    ribbon(painter, &tail, tail_w, fill);
    for (pts, w, peak) in &petals {
        ribbon(painter, pts, |t| w(t) + 1.2, |_, _| DARK);
        ribbon(painter, pts, |t| w(t), fill);
        let narrow = half(peak * 0.30, 0.8);
        ribbon(painter, pts, narrow, shine);
    }
    // The band that ties the petals together: dark ledge, brass, bright crown.
    let quad = |a0: f32, a1: f32, b0: f32, b1: f32, color: Color32| {
        let mut mesh = Mesh::default();
        for p in [place(a0, b0), place(a0, b1), place(a1, b1), place(a1, b0)] {
            mesh.colored_vertex(p, color);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(Shape::mesh(mesh));
    };
    quad(-0.075, 0.075, -0.205, 0.205, Color32::from_black_alpha(95));
    quad(-0.085, 0.065, -0.215, 0.195, DARK);
    quad(-0.070, 0.050, -0.200, 0.180, MID);
    quad(-0.040, 0.010, -0.195, 0.175, LIGHT);
    // Beads on the band ends and above the tip.
    for b in [-0.215, 0.195] {
        let c = place(-0.01, b);
        painter.circle_filled(c, 0.052 * size, DARK);
        painter.circle_filled(c, 0.040 * size, MID);
        painter.circle_filled(c + Vec2::new(-0.5, -0.5) * u, 0.016 * size, LIGHT);
    }
}

// --------------------------------------------------------------------- vine

/// A curling vine along `dir` for `len` pixels from `start` (corner-local),
/// swaying `amp` pixels, with a tendril spiral at each outward swing and a
/// leaf at each inward swing.
fn paint_vine(painter: &Painter, map: &Map, u: f32, start: Pos2, dir: Vec2, len: f32, amp: f32) {
    let normal = Vec2::new(-dir.y, dir.x);
    // `normal` points to the right of `dir`. For the side vine that is toward
    // the screen edge, so the tendrils curl inward with -normal (into the picture).
    let wavelength = 150.0 * u * (amp / (11.0 * u)).clamp(0.6, 1.0);
    let at = |s: f32| -> Pos2 {
        let phase = std::f32::consts::TAU * s / wavelength;
        start + dir * s + normal * (amp * phase.sin())
    };
    let n = (len / (2.5 * u)).max(8.0) as usize;
    let stem: Vec<Pos2> = (0..=n).map(|i| map.p(at(len * i as f32 / n as f32))).collect();
    let taper = |t: f32| -> f32 {
        let edge = (t.min(1.0 - t) * 14.0).clamp(0.0, 1.0);
        (1.0 + 0.6 * edge) * u.max(0.8)
    };

    let line = |pts: &[Pos2], w: f32, color: Color32| {
        painter.add(Shape::line(pts.to_vec(), Stroke::new(w, color)));
    };
    let shadow_off = Vec2::new(1.4, 1.6) * u;
    let shadow = |pts: &[Pos2], w: f32| {
        let moved: Vec<Pos2> = pts.iter().map(|p| *p + shadow_off).collect();
        line(&moved, w, Color32::from_black_alpha(85));
    };

    // Collect tendrils and leaves along the stem.
    let mut tendrils: Vec<Vec<Pos2>> = Vec::new();
    let mut leaves: Vec<Vec<Pos2>> = Vec::new();
    let mut berries: Vec<Pos2> = Vec::new();
    let mut k = 0;
    loop {
        let s_peak = wavelength * (0.25 + 0.5 * k as f32);
        if s_peak > len - 0.2 * wavelength {
            break;
        }
        let outward = k % 2 == 0; // sin = +1 at the first peak: swing toward +normal
        let sign = if outward { 1.0 } else { -1.0 };
        let anchor = at(s_peak);
        // Tendril: a spiral that starts tangent to the stem and tightens.
        let curl_side = -sign; // curl toward the middle line
        let r0 = (14.0 + 4.0 * (k % 3) as f32) * u * (amp / (11.0 * u)).clamp(0.5, 1.0);
        let spiral: Vec<Pos2> = (0..=34)
            .map(|i| {
                let f = i as f32 / 34.0;
                let ang = f * std::f32::consts::TAU * 1.7;
                let r = r0 * (1.0 - 0.85 * f);
                // Spiral centre is r0 away from the anchor along the curl side.
                let centre = anchor + normal * (curl_side * r0 * 0.9) + dir * (r0 * 0.6);
                let a0 = (if curl_side > 0.0 { std::f32::consts::PI } else { 0.0 }) + 0.0;
                let dirn = if k % 4 < 2 { 1.0 } else { -1.0 };
                let theta = a0 + dirn * ang;
                map.p(centre + normal * (theta.cos() * r) + dir * (theta.sin() * r))
            })
            .collect();
        tendrils.push(spiral);
        // Leaf on the opposite side of the stem, a quarter wave on.
        let s_leaf = s_peak + wavelength * 0.25;
        if s_leaf < len - 6.0 * u {
            let base = at(s_leaf);
            let tip = base + normal * (-sign * -1.0 * 0.0 + sign * 0.0) + normal * (sign * 22.0 * u) + dir * (-12.0 * u);
            let ctrl = base + normal * (sign * 16.0 * u) + dir * (6.0 * u);
            let curve = bezier(map.p(base), map.p(ctrl), map.p(tip), 14);
            leaves.push(curve);
        }
        berries.push(map.p(anchor + normal * (sign * 3.0 * u)));
        k += 1;
    }

    // Shadow, dark under-stroke, brass body, highlight.
    shadow(&stem, 3.0 * u.max(1.0));
    for sp in &tendrils {
        shadow(sp, 2.4 * u.max(1.0));
    }
    for leaf in &leaves {
        let moved: Vec<Pos2> = leaf.iter().map(|p| *p + shadow_off).collect();
        ribbon(painter, &moved, |t| 6.4 * u * (std::f32::consts::PI * t).sin().powf(0.8), |_, _| Color32::from_black_alpha(85));
    }
    line(&stem, 3.2 * u.max(1.0) + taper(0.5) * 0.0, DARK);
    for sp in &tendrils {
        line(sp, 2.6 * u.max(1.0), DARK);
    }
    for leaf in &leaves {
        ribbon(painter, leaf, |t| 6.4 * u * (std::f32::consts::PI * t).sin().powf(0.8) + 0.8, |_, _| DARK);
        ribbon(painter, leaf, |t| 5.4 * u * (std::f32::consts::PI * t).sin().powf(0.8), |_, side| brass(0.1 + 0.8 * side));
        painter.add(Shape::line(leaf.clone(), Stroke::new(0.8, Color32::from_rgba_unmultiplied(0x20, 0x12, 0x05, 200))));
    }
    line(&stem, 2.0 * u.max(1.0), MID);
    for sp in &tendrils {
        line(sp, 1.5 * u.max(1.0), MID);
    }
    line(&stem, 0.8, Color32::from_rgba_unmultiplied(0xff, 0xe8, 0xa8, 150));
    for b in berries {
        painter.circle_filled(b, 3.0 * u, DARK);
        painter.circle_filled(b, 2.2 * u, MID);
        painter.circle_filled(b + Vec2::new(-0.6, -0.6) * u, 0.9 * u, LIGHT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_portrait_screen_gets_no_frame() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(720.0, 1280.0));
        assert!(Geometry::new(screen, 28.0, 692.0).is_none());
    }

    #[test]
    fn a_wide_screen_keeps_the_ornament_clear_of_the_column() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
        let geo = Geometry::new(screen, 587.0, 1333.0).expect("1080p has side room");
        assert!(geo.left.right() <= 587.0 - KEEP_OUT + 0.01);
        assert!(geo.right.left() >= 1333.0 + KEEP_OUT - 0.01);
        assert!((geo.unit - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_toggle_defaults_on() {
        // Not set in the test environment unless the developer exports it.
        if std::env::var_os("CLOCKFACE_FRAME").is_none() {
            assert!(enabled());
        }
    }
}
