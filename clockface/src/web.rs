//! Browser entry point (`--features web`, wasm32-unknown-unknown).
//!
//! The same `paint_live` the Pi uses, inside eframe's web runner on glow
//! (WebGL1 is enough). There are no threads, files or subprocesses here: the
//! weather and calendar come from the clockface API (`/api/v1/raw`), the sky
//! and the Cycles of Life use the built-in tables, and `/api/v1/time` sets an
//! offset so the hands follow the Pi's clock.

use std::cell::RefCell;
use std::rc::Rc;

use chrono::{Duration as ChronoDuration, Local};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use crate::events::CalendarEvent;
#[cfg(not(feature = "web-thin"))]
use crate::kiosk::paint_live;
use crate::kiosk::{repaint_delay, KioskModel};
use crate::settings::{Place, Settings, Units};
use crate::sky::DaySky;
use crate::status::StatusLine;
use crate::weather::WeatherReport;

#[derive(Default)]
struct Feed {
    weather: Option<WeatherReport>,
    events: Option<Vec<CalendarEvent>>,
    place: Option<Place>,
    offset_ms: i64,
    fault: String,
    fetched_ms: f64,
}

struct WebClock {
    settings: Settings,
    feed: Rc<RefCell<Feed>>,
    api_base: String,
    log_url: String,
    frames: u32,
    window_start: f64,
    worst_ms: f64,
    sum_ms: f64,
    worst_gap: f64,
    last_frame: f64,
    first_frame_logged: bool,
    boot_ms: f64,
}

fn now_ms() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map(|p| p.now())
        .unwrap_or(0.0)
}

async fn get_json(url: &str) -> Result<serde_json::Value, String> {
    let window = web_sys::window().ok_or("no window")?;
    let resp = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|e| format!("{e:?}"))?;
    let resp: web_sys::Response = resp.dyn_into().map_err(|_| "not a response")?;
    if !resp.ok() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let text = wasm_bindgen_futures::JsFuture::from(resp.text().map_err(|e| format!("{e:?}"))?)
        .await
        .map_err(|e| format!("{e:?}"))?;
    let text = text.as_string().unwrap_or_default();
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn ping(url: String) {
    if url.is_empty() {
        return;
    }
    if let Some(window) = web_sys::window() {
        let _ = window.fetch_with_str(&url);
    }
}

fn place_from(v: &serde_json::Value) -> Option<Place> {
    Some(Place {
        name: v.get("name")?.as_str()?.to_owned(),
        latitude: v.get("latitude")?.as_f64()?,
        longitude: v.get("longitude")?.as_f64()?,
        units: if v.get("units").and_then(|u| u.as_str()) == Some("metric") {
            Units::Metric
        } else {
            Units::Imperial
        },
        tz: v.get("tz").and_then(|t| t.as_str()).map(str::to_owned),
    })
}

fn refresh(feed: Rc<RefCell<Feed>>, api_base: String) {
    feed.borrow_mut().fetched_ms = now_ms();
    wasm_bindgen_futures::spawn_local(async move {
        let sent = js_sys::Date::now();
        match get_json(&format!("{api_base}/api/v1/raw")).await {
            Ok(v) => {
                let back = js_sys::Date::now();
                let mut f = feed.borrow_mut();
                if let Some(ms) = v.pointer("/time/unix_ms").and_then(|x| x.as_f64()) {
                    f.offset_ms = (ms - (sent + back) / 2.0).round() as i64;
                }
                if let Some(w) = v.get("weather") {
                    if let Ok(w) = serde_json::from_value::<WeatherReport>(w.clone()) {
                        f.weather = Some(w);
                    }
                }
                if let Some(e) = v.get("events") {
                    if let Ok(e) = serde_json::from_value::<Vec<CalendarEvent>>(e.clone()) {
                        f.events = Some(e);
                    }
                }
                if let Some(p) = v.get("place").and_then(place_from) {
                    f.place = Some(p);
                }
                f.fault.clear();
            }
            Err(err) => feed.borrow_mut().fault = format!("API {err}"),
        }
    });
}

impl eframe::App for WebClock {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if cfg!(feature = "web-thin") {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            [0.0, 0.0, 0.0, 1.0]
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let t0 = now_ms();
        if t0 - self.feed.borrow().fetched_ms > 300_000.0 {
            refresh(Rc::clone(&self.feed), self.api_base.clone());
        }
        let (model, wake) = {
            let f = self.feed.borrow();
            let now = Local::now() + ChronoDuration::milliseconds(f.offset_ms);
            let place = f.place.clone().unwrap_or_else(|| self.settings.place.clone());
            let weather = f
                .weather
                .clone()
                .unwrap_or_else(|| WeatherReport::unavailable(&place));
            let events = f.events.clone().unwrap_or_else(crate::events::examples);
            let sky = DaySky::builtin(now, &place);
            let status = StatusLine {
                hostname: "tv".into(),
                address: None,
                warning: String::new(),
                alert: f.fault.clone(),
            };
            (
                KioskModel {
                    now,
                    place,
                    weather,
                    events,
                    sky,
                    status,
                    sun: None,
                    barometer_hours: self.settings.barometer_hours,
                    cycles: None,
                },
                repaint_delay(now),
            )
        };
        ui.ctx().request_repaint_after(wake);
        let screen = ui.ctx().viewport_rect();
        let (center, diameter) = self.settings.placement(screen.size());
        #[cfg(feature = "web-thin")]
        {
            crate::roman::paint_hands(
                ui.painter(),
                center,
                diameter,
                model.now,
                &crate::roman::RomanClockStyle::default(),
                model.weather.wind_hand(),
            );
        }
        #[cfg(not(feature = "web-thin"))]
        paint_live(ui.painter(), screen, center, diameter, &model);

        let t1 = now_ms();
        let cpu = t1 - t0;
        if !self.first_frame_logged {
            self.first_frame_logged = true;
            ping(format!(
                "{}?event=first_frame&boot_ms={:.0}&first_ui_ms={:.0}&w={:.0}&h={:.0}&ppp={:.2}",
                self.log_url,
                t1 - self.boot_ms,
                cpu,
                screen.width(),
                screen.height(),
                ui.ctx().pixels_per_point()
            ));
            self.window_start = t1;
        }
        self.frames += 1;
        self.sum_ms += cpu;
        self.worst_ms = self.worst_ms.max(cpu);
        if self.last_frame > 0.0 {
            self.worst_gap = self.worst_gap.max(t0 - self.last_frame);
        }
        self.last_frame = t0;
        if t1 - self.window_start >= 10_000.0 {
            let secs = (t1 - self.window_start) / 1000.0;
            ping(format!(
                "{}?event=stats&fps={:.1}&avg_ms={:.1}&worst_ms={:.1}&worst_gap_ms={:.0}&frames={}&fault={}",
                self.log_url,
                f64::from(self.frames) / secs,
                self.sum_ms / f64::from(self.frames.max(1)),
                self.worst_ms,
                self.worst_gap,
                self.frames,
                js_sys::encode_uri_component(&self.feed.borrow().fault)
            ));
            self.frames = 0;
            self.sum_ms = 0.0;
            self.worst_ms = 0.0;
            self.worst_gap = 0.0;
            self.window_start = t1;
        }
    }
}

/// Start the clock on `<canvas id=canvas_id>`. `api_base` is e.g.
/// `http://10.0.0.186:8080`. `log_url`, when not empty, gets GET pings with
/// startup and frame-time stats every ten seconds. `gl` is "webgl1" or "best".
#[wasm_bindgen]
pub async fn start_clockface(
    canvas_id: String,
    api_base: String,
    log_url: String,
    boot_ms: f64,
    gl: String,
) -> Result<(), JsValue> {
    let document = web_sys::window()
        .and_then(|w| w.document())
        .ok_or_else(|| JsValue::from_str("no document"))?;
    let canvas = document
        .get_element_by_id(&canvas_id)
        .ok_or_else(|| JsValue::from_str("no canvas"))?
        .dyn_into::<web_sys::HtmlCanvasElement>()?;
    let feed = Rc::new(RefCell::new(Feed::default()));
    let options = eframe::WebOptions {
        // "webgl1" forces the TV's path on a desktop browser for testing.
        webgl_context_option: if gl == "webgl1" {
            eframe::WebGlContextOption::WebGl1
        } else {
            eframe::WebGlContextOption::BestFirst
        },
        ..Default::default()
    };
    let api = api_base.trim_end_matches('/').to_owned();
    eframe::WebRunner::new()
        .start(
            canvas,
            options,
            Box::new(move |cc| {
                #[cfg(not(feature = "web-thin"))]
                crate::fonts::install_fonts(&cc.egui_ctx);
                // egui's built-in Ctrl+Q must not reach the TV build.
                cc.egui_ctx.options_mut(|o| o.quit_shortcuts.clear());
                refresh(Rc::clone(&feed), api.clone());
                Ok(Box::new(WebClock {
                    settings: Settings::default(),
                    feed,
                    api_base: api,
                    log_url,
                    frames: 0,
                    window_start: 0.0,
                    worst_ms: 0.0,
                    sum_ms: 0.0,
                    worst_gap: 0.0,
                    last_frame: 0.0,
                    first_frame_logged: false,
                    boot_ms,
                }))
            }),
        )
        .await
}
