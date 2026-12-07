//! Venus beside the sun in the sky quarter (#88).
//!
//! A light ephemeris: Paul Schlyter's low-precision mean orbital elements
//! ("How to compute planetary positions") for Venus and for the Sun (that is,
//! Earth), Kepler's equation by iteration, heliocentric ecliptic coordinates,
//! then geocentric by adding the Sun's geocentric vector. Good to a fraction of
//! a degree for elongation, which is all the dial needs. No tables, no I/O.

use chrono::{DateTime, Utc};
use egui::{Color32, Painter, Pos2};

/// What the sky shows. `CLOCKFACE_VENUS=off|standard|ominous` (default standard).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VenusMode {
    Off,
    Standard,
    /// Planned (#88): the 8-year rose trace and the red pulse. Draws as standard for now.
    Ominous,
}

pub fn mode() -> VenusMode {
    match std::env::var("CLOCKFACE_VENUS").unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "off" | "0" | "false" | "no" => VenusMode::Off,
        "ominous" => VenusMode::Ominous,
        _ => VenusMode::Standard,
    }
}

/// Venus as seen from Earth.
#[derive(Clone, Copy, Debug)]
pub struct Venus {
    /// Angle from the Sun, degrees (0–~47.8).
    pub elongation: f64,
    /// True when Venus is east of the Sun: the evening star.
    pub evening: bool,
    /// Illuminated fraction of the disc, 0–1.
    pub illuminated: f64,
    /// Distance from Earth, AU.
    pub distance: f64,
}

fn rev(x: f64) -> f64 {
    x.rem_euclid(360.0)
}

/// Solve Kepler's equation; returns (true anomaly deg, radius) for mean anomaly `m` deg.
fn kepler(m: f64, e: f64, a: f64) -> (f64, f64) {
    let m = m.to_radians();
    let mut ecc = m + e * m.sin() * (1.0 + e * m.cos());
    for _ in 0..8 {
        ecc -= (ecc - e * ecc.sin() - m) / (1.0 - e * ecc.cos());
    }
    let xv = a * (ecc.cos() - e);
    let yv = a * (1.0 - e * e).sqrt() * ecc.sin();
    (yv.atan2(xv).to_degrees(), xv.hypot(yv))
}

pub fn venus_at(now: DateTime<Utc>) -> Venus {
    let jd = now.timestamp() as f64 / 86_400.0 + 2_440_587.5;
    let d = jd - 2_451_543.5;
    // The Sun (geocentric), Schlyter's elements.
    let ws = 282.9404 + 4.70935e-5 * d;
    let es = 0.016709 - 1.151e-9 * d;
    let ms = rev(356.0470 + 0.985_600_258_5 * d);
    let (vs, rs) = kepler(ms, es, 1.0);
    let lon_s = (vs + ws).to_radians();
    let sun = [rs * lon_s.cos(), rs * lon_s.sin(), 0.0];
    // Venus (heliocentric).
    let n = (76.6799 + 2.46590e-5 * d).to_radians();
    let i = (3.3946 + 2.75e-8 * d).to_radians();
    let w = 54.8910 + 1.38374e-5 * d;
    let e = 0.006773 - 1.302e-9 * d;
    let m = rev(48.0052 + 1.602_130_224_4 * d);
    let (v, r) = kepler(m, e, 0.723_330);
    let u = (v + w).to_radians();
    let helio = [
        r * (n.cos() * u.cos() - n.sin() * u.sin() * i.cos()),
        r * (n.sin() * u.cos() + n.cos() * u.sin() * i.cos()),
        r * u.sin() * i.sin(),
    ];
    let geo = [helio[0] + sun[0], helio[1] + sun[1], helio[2] + sun[2]];
    let dist = (geo[0] * geo[0] + geo[1] * geo[1] + geo[2] * geo[2]).sqrt();
    let dot = geo[0] * sun[0] + geo[1] * sun[1];
    let elongation = (dot / (dist * rs)).clamp(-1.0, 1.0).acos().to_degrees();
    // East of the Sun when Venus's longitude leads the Sun's.
    let lead = rev(geo[1].atan2(geo[0]).to_degrees() - lon_s.to_degrees());
    let evening = lead < 180.0;
    let cos_phase = ((r * r + dist * dist - rs * rs) / (2.0 * r * dist)).clamp(-1.0, 1.0);
    Venus { elongation, evening, illuminated: (1.0 + cos_phase) * 0.5, distance: dist }
}

/// Venus beside the sun disc in the upper-left quarter. Evening star sits up
/// and toward 12 (it follows the sun); morning star sits down toward 9 (it
/// leads it). Distance from the sun disc grows with elongation. Hidden within
/// 5° of the Sun (lost in its glare).
pub fn paint(painter: &Painter, sun_at: Pos2, sun_r: f32, aperture: f32, venus: &Venus) {
    if venus.elongation < 5.0 {
        return;
    }
    let reach = (venus.elongation / 47.0).clamp(0.0, 1.0) as f32;
    let dist = sun_r * 1.18 + aperture * 0.13 * reach;
    let angle = if venus.evening { 40.0f32 } else { 230.0f32 }.to_radians();
    let dir = egui::vec2(angle.sin(), -angle.cos());
    let at = sun_at + dir * dist;
    let r = (aperture * 0.028).max(2.5);
    // Brightest near greatest elongation (a thinner but nearer crescent).
    let bright = 0.55 + 0.45 * (venus.elongation as f32 / 40.0).min(1.0);
    for (k, a) in [(3.2f32, 0.10f32), (2.0, 0.20), (1.4, 0.35)] {
        painter.circle_filled(at, r * k, Color32::from_rgba_unmultiplied(255, 244, 214, (255.0 * a * bright) as u8));
    }
    painter.circle_filled(at, r, Color32::from_rgb(255, 250, 232));
    // Phase: shade the side away from the sun. A thin crescent near inferior conjunction.
    let dark = (1.0 - venus.illuminated as f32).clamp(0.0, 1.0);
    if dark > 0.15 {
        let away = -dir;
        painter.circle_filled(at + away * r * 2.0 * (1.0 - dark), r * 0.98, Color32::from_rgb(8, 8, 12));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(y: i32, m: u32, d: u32) -> Venus {
        venus_at(Utc.with_ymd_and_hms(y, m, d, 12, 0, 0).unwrap())
    }

    #[test]
    fn greatest_eastern_elongation_2025_01_10() {
        // Published: 47.2° east, evening star.
        let v = at(2025, 1, 10);
        assert!(v.evening, "{v:?}");
        assert!((v.elongation - 47.2).abs() < 1.5, "{v:?}");
        assert!((v.illuminated - 0.5).abs() < 0.08, "{v:?}");
    }

    #[test]
    fn greatest_western_elongation_2025_06_01() {
        // Published: 45.9° west, morning star.
        let v = at(2025, 6, 1);
        assert!(!v.evening, "{v:?}");
        assert!((v.elongation - 45.9).abs() < 1.5, "{v:?}");
    }

    #[test]
    fn inferior_conjunction_2025_03_23() {
        // Venus passed about 8° north of the Sun, a hair-thin crescent, nearest Earth.
        let v = at(2025, 3, 23);
        assert!(v.elongation < 10.0, "{v:?}");
        assert!(v.illuminated < 0.02, "{v:?}");
        assert!(v.distance < 0.30, "{v:?}");
        // It switches from evening to morning star around now.
        assert!(at(2025, 3, 10).evening && !at(2025, 4, 5).evening);
    }
}
