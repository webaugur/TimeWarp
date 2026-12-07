//! Read-only JSON HTTP API for LAN clients (Tizen TV, etc.).
//!
//! Bound with `--api-bind host:port` (default off). Serves `/api/v1/...` with
//! CORS `*`. Snapshots come from the live kiosk state via [`ApiHandle`].

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Datelike, Local, Timelike};
use serde::Serialize;

use crate::chime::{self, AudioSettings, Mark};
use crate::events::{self, CalendarEvent};
use crate::settings::{Place, Units};
use crate::sky::{self, DaySky};
use crate::status::StatusLine;
use crate::weather::{self, WeatherReport};

pub(crate) const API_VERSION: &str = "1";

/// Shared live snapshot the HTTP thread serves.
#[derive(Clone)]
pub struct ApiHandle {
    inner: Arc<RwLock<ApiSnapshot>>,
    started: Instant,
}

impl ApiHandle {
    pub fn new(initial: ApiSnapshot) -> Self {
        Self {
            inner: Arc::new(RwLock::new(initial)),
            started: Instant::now(),
        }
    }

    pub fn publish(&self, snap: ApiSnapshot) {
        if let Ok(mut guard) = self.inner.write() {
            *guard = snap;
        }
    }

    pub fn snapshot(&self) -> ApiSnapshot {
        self.inner
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    pub fn uptime_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ApiSnapshot {
    pub place: PlaceDto,
    pub weather: WeatherDto,
    pub sky: SkyDto,
    pub events: Vec<EventDto>,
    pub boards: BoardsDto,
    pub chime: ChimeDto,
    pub status: StatusDto,
    pub cycles_color: Option<String>,
    /// Native weather and calendar for `/api/v1/raw`, which the web build reads.
    #[serde(skip)]
    pub raw_weather: Option<WeatherReport>,
    #[serde(skip)]
    pub raw_events: Vec<CalendarEvent>,
    /// The rest of the kiosk model, so `/api/v1/plate.png` paints what the Pi paints.
    #[serde(skip)]
    pub raw_place: Option<Place>,
    #[serde(skip)]
    pub raw_sky: Option<DaySky>,
    #[serde(skip)]
    pub raw_cycles: Option<crate::cycles::CycleTable>,
    #[serde(skip)]
    pub raw_status: Option<StatusLine>,
}

impl ApiSnapshot {
    pub fn from_parts(
        now: DateTime<Local>,
        place: &Place,
        weather: &WeatherReport,
        sky: &DaySky,
        events: &[CalendarEvent],
        cycles: Option<&crate::cycles::CycleTable>,
        status: &StatusLine,
        audio: &AudioSettings,
    ) -> Self {
        let color = cycles
            .and_then(|t| t.color_name_at(now))
            .unwrap_or_else(|| crate::cycles::period_color_name(now).to_owned());
        Self {
            place: PlaceDto::from(place),
            weather: WeatherDto::from(weather),
            sky: SkyDto::from(sky),
            events: events::upcoming(events, now.date_naive(), 8)
                .into_iter()
                .map(EventDto::from)
                .collect(),
            boards: BoardsDto::build(now, weather, sky, events, cycles),
            chime: ChimeDto::from_now(now, audio),
            status: StatusDto::from(status),
            cycles_color: Some(color),
            raw_weather: Some(weather.clone()),
            raw_events: events.to_vec(),
            raw_place: Some(place.clone()),
            raw_sky: Some(sky.clone()),
            raw_cycles: cycles.cloned(),
            raw_status: Some(status.clone()),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct PlaceDto {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub units: String,
    pub tz: Option<String>,
}

impl PlaceDto {
    fn from(p: &Place) -> Self {
        Self {
            name: p.name.clone(),
            latitude: p.latitude,
            longitude: p.longitude,
            units: match p.units {
                Units::Imperial => "imperial".into(),
                Units::Metric => "metric".into(),
            },
            tz: p.tz.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct WeatherDto {
    pub fetched_unix: i64,
    pub temperature: Option<f32>,
    pub code: Option<i32>,
    pub condition: String,
    pub wind: Option<f32>,
    pub wind_direction_10m: Option<f32>,
    pub cloud_cover: Option<u8>,
    pub apparent_temperature: Option<f32>,
    pub pressure_hpa: Option<f32>,
    pub note: String,
    pub daily: Vec<DailyDto>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DailyDto {
    pub date: String,
    pub weekday: String,
    pub code: i32,
    pub condition: String,
    pub mark: String,
    pub high: f32,
    pub low: f32,
}

impl WeatherDto {
    fn from(w: &WeatherReport) -> Self {
        let temperature = if w.temperature.is_finite() {
            Some(w.temperature)
        } else {
            None
        };
        Self {
            fetched_unix: w.fetched_unix,
            temperature,
            code: w.code,
            condition: w.condition.clone(),
            wind: w.wind,
            wind_direction_10m: w.wind_direction_10m,
            cloud_cover: w.cloud_cover,
            apparent_temperature: w.apparent_temperature,
            pressure_hpa: w.pressure_hpa,
            note: w.note.clone(),
            daily: w
                .daily
                .iter()
                .map(|d| DailyDto {
                    date: d.date.clone(),
                    weekday: weather::weekday_short(&d.date),
                    code: d.code,
                    condition: weather::condition_name(d.code).into(),
                    mark: weather::condition_mark(d.code).into(),
                    high: d.high,
                    low: d.low,
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SkyDto {
    pub sunrise: Option<String>,
    pub sunset: Option<String>,
    pub sunrise_unix: Option<f64>,
    pub sunset_unix: Option<f64>,
    pub season: String,
    pub moon_phase: f64,
    pub moon_name: String,
    pub moonrise: Option<String>,
    pub moonset: Option<String>,
    pub moonrise_unix: Option<f64>,
    pub moonset_unix: Option<f64>,
}

impl SkyDto {
    fn from(s: &DaySky) -> Self {
        Self {
            sunrise: s.sunrise_unix.map(sky::format_local_hm),
            sunset: s.sunset_unix.map(sky::format_local_hm),
            sunrise_unix: s.sunrise_unix,
            sunset_unix: s.sunset_unix,
            season: s.season.clone(),
            moon_phase: s.moon_phase,
            moon_name: s.moon_name.clone(),
            moonrise: s.moonrise_unix.map(sky::format_local_hm),
            moonset: s.moonset_unix.map(sky::format_local_hm),
            moonrise_unix: s.moonrise_unix,
            moonset_unix: s.moonset_unix,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct EventDto {
    pub date: String,
    pub title: String,
    pub time: String,
    pub mark: String,
    pub when: String,
}

impl EventDto {
    fn from(e: CalendarEvent) -> Self {
        let mark = events::event_mark(&e.title, &e.time, &e.date).to_owned();
        let when = events::short_when(&e);
        Self {
            date: e.date,
            title: e.title,
            time: e.time,
            mark,
            when,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct BoardsDto {
    pub left: BoardDto,
    pub right: BoardDto,
}

#[derive(Clone, Debug, Serialize)]
pub struct BoardDto {
    pub kind: String,
    pub heading: String,
    pub lines: Vec<String>,
}

impl BoardsDto {
    fn build(
        now: DateTime<Local>,
        weather: &WeatherReport,
        sky: &DaySky,
        events: &[CalendarEvent],
        cycles: Option<&crate::cycles::CycleTable>,
    ) -> Self {
        let color = cycles
            .and_then(|t| t.color_name_at(now))
            .unwrap_or_else(|| crate::cycles::period_color_name(now).to_owned());
        let heading_left = format!(
            "\u{1F55B} {:02}:{:02} {} {}",
            now.hour(),
            now.minute(),
            crate::swatch::format_swatch(&now),
            color.to_ascii_uppercase()
        );
        let mut left_lines = Vec::new();
        let rows = events::upcoming(events, now.date_naive(), 4);
        if rows.is_empty() {
            left_lines.push("\u{1F4C5} Nothing on the calendar".into());
        } else {
            for e in rows {
                left_lines.push(format!(
                    "{} {}",
                    events::event_mark(&e.title, &e.time, &e.date),
                    e.title
                ));
                let when = if e.time.is_empty() || e.time.eq_ignore_ascii_case("all day") {
                    events::short_when(&e)
                } else {
                    format!("\u{23F3} {}", events::short_when(&e))
                };
                left_lines.push(format!("  {when}"));
            }
        }

        let heading_right = format!("\u{1F4C5} {}", board_date(now));
        let mut right_lines = Vec::new();
        if let Some(u) = sky.sunrise_unix {
            right_lines.push(format!("\u{2B06} Sunrise  {}", sky::format_local_hm(u)));
        }
        if let Some(u) = sky.sunset_unix {
            right_lines.push(format!("\u{2B07} Sunset   {}", sky::format_local_hm(u)));
        }
        right_lines.push(format!("\u{1F31E} {}", sky.season));
        right_lines.push(format!("\u{1F319} {}", sky.moon_name));
        if let Some(u) = sky.moonrise_unix {
            right_lines.push(format!("\u{2B06} Moonrise  {}", sky::format_local_hm(u)));
        }
        if let Some(u) = sky.moonset_unix {
            right_lines.push(format!("\u{2B07} Moonset   {}", sky::format_local_hm(u)));
        }
        if weather.daily.is_empty() {
            right_lines.push("Forecast unavailable".into());
        } else {
            for d in weather.daily.iter().take(5) {
                let mark = weather::condition_mark(d.code);
                let brief = brief_condition(d.code);
                if mark.is_empty() {
                    right_lines.push(format!(
                        "{} {} {:.0}/{:.0}",
                        weather::weekday_short(&d.date),
                        brief,
                        d.high,
                        d.low
                    ));
                } else {
                    right_lines.push(format!(
                        "{mark} {} {} {:.0}/{:.0}",
                        weather::weekday_short(&d.date),
                        brief,
                        d.high,
                        d.low
                    ));
                }
            }
        }
        if let Some(t) = weather.temperature.is_finite().then_some(weather.temperature) {
            right_lines.insert(
                0,
                format!(
                    "Now {:.0}° {}",
                    t,
                    weather.condition
                ),
            );
        }

        Self {
            left: BoardDto {
                kind: "calendar".into(),
                heading: heading_left,
                lines: left_lines,
            },
            right: BoardDto {
                kind: "forecast".into(),
                heading: heading_right,
                lines: right_lines,
            },
        }
    }
}

fn board_date(now: DateTime<Local>) -> String {
    const DAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
    const MONTHS: [&str; 13] = [
        "", "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ];
    format!(
        "{} {} {} {}",
        DAYS[now.weekday().num_days_from_sunday() as usize],
        MONTHS[now.month() as usize],
        now.day(),
        now.year()
    )
}

fn brief_condition(code: i32) -> &'static str {
    match code {
        0 => "clear",
        1..=3 => "cloud",
        45 | 48 => "fog",
        51..=67 | 80..=82 => "rain",
        71..=77 | 85 | 86 => "snow",
        95..=99 => "storm",
        _ => "—",
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ChimeDto {
    pub audio_enabled: bool,
    pub muted: bool,
    pub mute_chimes: bool,
    pub tick: String,
    pub next_mark: Option<String>,
    pub next_at_local: Option<String>,
    pub bell_count_next_hour: u32,
}

impl ChimeDto {
    fn from_now(now: DateTime<Local>, audio: &AudioSettings) -> Self {
        let muted = chime::is_muted(audio);
        let (next_mark, next_at) = next_chime(now);
        Self {
            audio_enabled: audio.enabled,
            muted,
            mute_chimes: audio.mute_chimes,
            tick: audio.tick.clone(),
            next_mark: next_mark.map(|m| mark_name(m).into()),
            next_at_local: next_at,
            bell_count_next_hour: chime::bell_count((now.hour() + 1) % 24),
        }
    }
}

fn mark_name(m: Mark) -> &'static str {
    match m {
        Mark::Hour => "hour",
        Mark::Quarter => "quarter",
        Mark::Half => "half",
    }
}

fn next_chime(now: DateTime<Local>) -> (Option<Mark>, Option<String>) {
    let minute = now.minute();
    let second = now.second();
    // search next 60 minutes of :00/:15/:30/:45
    for add in 0..61u32 {
        let _total = minute * 60 + second + add * 60;
        // only check exact minute marks at second 0 relative to future minutes
        let future_min = (minute + add) % 60;
        if add == 0 && second != 0 {
            continue;
        }
        if let Some(mark) = chime::mark_at(future_min) {
            if add == 0 && second == 0 {
                return (
                    Some(mark),
                    Some(format!("{:02}:{:02}:00", now.hour(), future_min)),
                );
            }
            if add > 0 {
                let hour = (now.hour() + (minute + add) / 60) % 24;
                let m = (minute + add) % 60;
                return (Some(mark), Some(format!("{hour:02}:{m:02}:00")));
            }
        }
    }
    (None, None)
}

#[derive(Clone, Debug, Serialize)]
pub struct StatusDto {
    pub hostname: String,
    pub address: Option<String>,
    pub warning: String,
    pub alert: String,
    pub version: String,
}

impl StatusDto {
    fn from(s: &StatusLine) -> Self {
        Self {
            hostname: s.hostname.clone(),
            address: s.address.clone(),
            warning: s.warning.clone(),
            alert: s.alert.clone(),
            version: StatusLine::version_text(),
        }
    }
}

#[derive(Serialize)]
struct TimeResponse {
    api_version: &'static str,
    /// UTC epoch milliseconds at response generation.
    unix_ms: i64,
    /// ISO-8601 local timestamp with offset.
    iso_local: String,
    /// IANA timezone when known.
    timezone: Option<String>,
    /// Minutes east of UTC (chrono: east-positive; JS getTimezoneOffset is west-positive).
    utc_offset_minutes: i32,
    /// Server monotonic milliseconds since process start (for RTT bookkeeping).
    mono_ms: u64,
    /// Future-proof: ntp | rtc | gps | local
    time_source: String,
    sync: SyncDto,
    power: PowerDto,
}

#[derive(Serialize)]
struct SyncDto {
    /// chronyc system time offset in ms, when available.
    offset_ms: Option<f64>,
    stratum: Option<u32>,
    last_sync: Option<String>,
}

#[derive(Serialize)]
struct PowerDto {
    on_battery: Option<bool>,
    battery_pct: Option<u8>,
}

#[derive(Serialize)]
struct HealthResponse {
    api_version: &'static str,
    ok: bool,
    service: &'static str,
    version: String,
    uptime_secs: u64,
    bind: String,
}

/// Spawn the HTTP listener. Returns immediately; serves until process exit.
pub fn spawn(bind: SocketAddr, handle: ApiHandle, timezone_hint: Option<String>) -> Result<(), String> {
    let listener = TcpListener::bind(bind).map_err(|e| format!("api bind {bind}: {e}"))?;
    listener
        .set_nonblocking(false)
        .map_err(|e| format!("api listen: {e}"))?;
    eprintln!("clockface: api listening on http://{bind}/api/v1/");
    let bind_str = bind.to_string();
    thread::Builder::new()
        .name("clockface-api".into())
        .spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(stream) => {
                        let handle = handle.clone();
                        let bind_str = bind_str.clone();
                        let tz = timezone_hint.clone();
                        thread::spawn(move || {
                            if let Err(err) = handle_client(stream, &handle, &bind_str, tz.as_deref())
                            {
                                eprintln!("clockface api: {err}");
                            }
                        });
                    }
                    Err(err) => eprintln!("clockface api accept: {err}"),
                }
            }
        })
        .map_err(|e| format!("api thread: {e}"))?;
    Ok(())
}

fn handle_client(
    mut stream: TcpStream,
    handle: &ApiHandle,
    bind_str: &str,
    tz_hint: Option<&str>,
) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 4096];
    let n = stream.read(&mut buf).map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(());
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let full_path = parts.next().unwrap_or("/");
    let path = full_path.split('?').next().unwrap_or(full_path);

    if method == "OPTIONS" {
        return write_response(&mut stream, 204, "text/plain", b"");
    }
    if method != "GET" && method != "HEAD" {
        return write_response(
            &mut stream,
            405,
            "application/json",
            br#"{"error":"method not allowed"}"#,
        );
    }

    if path == "/api/v1/plate.png" {
        let query = full_path.split_once('?').map(|(_, q)| q).unwrap_or("");
        let arg = |key: &str, default: u32| {
            query
                .split('&')
                .filter_map(|kv| kv.split_once('='))
                .find(|(k, _)| *k == key)
                .and_then(|(_, v)| v.parse::<u32>().ok())
                .unwrap_or(default)
                .clamp(64, 3840)
        };
        let (w, h) = (arg("w", 1920), arg("h", 1080));
        // `window=1`: the landscape video window is transparent (the TV draws
        // the backdrop and the video under the plate).
        let window = query
            .split('&')
            .any(|kv| kv == "window=1" || kv == "window=true");
        return match plate_png(handle, w, h, window) {
            Ok(png) => write_response(&mut stream, 200, "image/png", &png),
            Err(err) => write_response(
                &mut stream,
                500,
                "application/json",
                serde_json::json!({ "error": err }).to_string().as_bytes(),
            ),
        };
    }

    if path == "/api/v1/backdrop.png" {
        let query = full_path.split_once('?').map(|(_, q)| q).unwrap_or("");
        let arg = |key: &str, default: u32| {
            query
                .split('&')
                .filter_map(|kv| kv.split_once('='))
                .find(|(k, _)| *k == key)
                .and_then(|(_, v)| v.parse::<u32>().ok())
                .unwrap_or(default)
                .clamp(64, 3840)
        };
        return match backdrop_png(arg("w", 1920), arg("h", 1080)) {
            Ok(png) => write_response(&mut stream, 200, "image/png", &png),
            Err(err) => write_response(
                &mut stream,
                404,
                "application/json",
                serde_json::json!({ "error": err }).to_string().as_bytes(),
            ),
        };
    }
    if path == "/api/v1/video.mp4" {
        return match crate::video::local_file() {
            Some(file) => {
                let range = lines
                    .clone()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.trim().eq_ignore_ascii_case("range").then(|| v.trim().to_owned())
                    });
                crate::video::serve(&mut stream, &file, range.as_deref(), method == "HEAD")
            }
            None => write_response(
                &mut stream,
                404,
                "application/json",
                br#"{"error":"no local video (CLOCKFACE_VIDEO)"}"#,
            ),
        };
    }

    let body = match path {
        "/api/v1/video" => {
            serde_json::to_vec(&crate::video::config_json()).map_err(|e| e.to_string())?
        }
        "/api/v1/health" | "/api/v1/version" => {
            let body = HealthResponse {
                api_version: API_VERSION,
                ok: true,
                service: "clockface",
                version: format!("v{}", env!("CARGO_PKG_VERSION")),
                uptime_secs: handle.uptime_secs(),
                bind: bind_str.to_owned(),
            };
            serde_json::to_vec(&body).map_err(|e| e.to_string())?
        }
        "/api/v1/time" => {
            let body = time_payload(handle, tz_hint);
            serde_json::to_vec(&body).map_err(|e| e.to_string())?
        }
        "/api/v1/raw" => {
            let snap = handle.snapshot();
            let now = time_payload(handle, tz_hint);
            serde_json::to_vec(&serde_json::json!({
                "api_version": API_VERSION,
                "time": now,
                "place": snap.place,
                "weather": snap.raw_weather,
                "events": snap.raw_events,
            }))
            .map_err(|e| e.to_string())?
        }
        "/api/v1/state" => {
            let snap = handle.snapshot();
            let now = time_payload(handle, tz_hint);
            let body = serde_json::json!({
                "api_version": API_VERSION,
                "time": now,
                "place": snap.place,
                "weather": snap.weather,
                "sky": snap.sky,
                "events": snap.events,
                "boards": snap.boards,
                "chime": snap.chime,
                "status": snap.status,
                "cycles_color": snap.cycles_color,
            });
            serde_json::to_vec(&body).map_err(|e| e.to_string())?
        }
        "/api/v1/boards" => {
            let snap = handle.snapshot();
            serde_json::to_vec(&serde_json::json!({
                "api_version": API_VERSION,
                "boards": snap.boards,
            }))
            .map_err(|e| e.to_string())?
        }
        "/api/v1/weather" => {
            let snap = handle.snapshot();
            serde_json::to_vec(&serde_json::json!({
                "api_version": API_VERSION,
                "weather": snap.weather,
            }))
            .map_err(|e| e.to_string())?
        }
        "/api/v1/sky" | "/api/v1/mural" => {
            let snap = handle.snapshot();
            serde_json::to_vec(&serde_json::json!({
                "api_version": API_VERSION,
                "sky": snap.sky,
            }))
            .map_err(|e| e.to_string())?
        }
        "/api/v1/events" => {
            let snap = handle.snapshot();
            serde_json::to_vec(&serde_json::json!({
                "api_version": API_VERSION,
                "events": snap.events,
            }))
            .map_err(|e| e.to_string())?
        }
        "/api/v1/chime" => {
            let snap = handle.snapshot();
            serde_json::to_vec(&serde_json::json!({
                "api_version": API_VERSION,
                "chime": snap.chime,
            }))
            .map_err(|e| e.to_string())?
        }
        "/" => br#"{"service":"clockface","api":"/api/v1/health"}"#.to_vec(),
        _ => {
            return write_response(
                &mut stream,
                404,
                "application/json",
                br#"{"error":"not found"}"#,
            );
        }
    };

    if method == "HEAD" {
        write_response(&mut stream, 200, "application/json", b"")?;
    } else {
        write_response(&mut stream, 200, "application/json", &body)?;
    }
    Ok(())
}

fn time_payload(handle: &ApiHandle, tz_hint: Option<&str>) -> TimeResponse {
    let now = Local::now();
    let unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let offset_secs = now.offset().local_minus_utc();
    let tz = tz_hint
        .map(str::to_owned)
        .or_else(|| handle.snapshot().place.tz.clone());
    let (time_source, sync) = chrony_sync();
    TimeResponse {
        api_version: API_VERSION,
        unix_ms,
        iso_local: now.to_rfc3339(),
        timezone: tz,
        utc_offset_minutes: offset_secs / 60,
        mono_ms: handle.uptime_secs().saturating_mul(1000),
        time_source,
        sync,
        power: PowerDto {
            on_battery: None,
            battery_pct: None,
        },
    }
}

fn chrony_sync() -> (String, SyncDto) {
    let empty = SyncDto {
        offset_ms: None,
        stratum: None,
        last_sync: None,
    };
    let output = match std::process::Command::new("chronyc")
        .args(["tracking"])
        .output()
    {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => return ("local".into(), empty),
    };
    let mut offset_ms = None;
    let mut stratum = None;
    let mut last_sync = None;
    let mut source = "ntp".to_owned();
    for line in output.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("System time") {
            // "System time     : 0.000000123 seconds slow of NTP time"
            if let Some(num) = rest.split_whitespace().find(|t| t.contains('.')) {
                if let Ok(secs) = num.parse::<f64>() {
                    let sign = if rest.contains("slow") { -1.0 } else { 1.0 };
                    offset_ms = Some(sign * secs * 1000.0);
                }
            }
        } else if let Some(rest) = line.strip_prefix("Stratum") {
            if let Some(num) = rest.split_whitespace().find(|t| t.chars().all(|c| c.is_ascii_digit())) {
                stratum = num.parse().ok();
            }
        } else if let Some(rest) = line.strip_prefix("Last offset") {
            // fallback
            if offset_ms.is_none() {
                if let Some(num) = rest.split_whitespace().find(|t| t.contains('.')) {
                    if let Ok(secs) = num.parse::<f64>() {
                        offset_ms = Some(secs * 1000.0);
                    }
                }
            }
        } else if let Some(rest) = line.strip_prefix("Ref time (UTC)") {
            last_sync = Some(rest.trim_start_matches(" : ").trim().to_owned());
        } else if line.starts_with("Reference ID") && line.to_ascii_lowercase().contains("gps") {
            source = "gps".into();
        }
    }
    (source, SyncDto {
        offset_ms,
        stratum,
        last_sync,
    })
}

/// The static plate (everything but the hands) at `w`x`h`, as PNG, for
/// clients that draw only the hands (the TV). Placement is
/// `Settings::default().placement`, which the web build uses too.
///
/// The software raster is slow on a Pi 3 (seconds), so requests never render:
/// they read the newest finished PNG. The first request for a size starts a
/// low-priority background thread that renders the plate for the *next* minute
/// at :40 of every minute (so it is current when the minute turns) for as long
/// as clients keep asking (5 minutes), then goes idle. Only the first request
/// waits.
fn plate_png(handle: &ApiHandle, w: u32, h: u32, window: bool) -> Result<Vec<u8>, String> {
    use std::sync::Condvar;
    struct State {
        size: (u32, u32, bool),
        png: Option<Arc<Vec<u8>>>,
        wanted_at: Instant,
        running: bool,
    }
    static STATE: Mutex<Option<State>> = Mutex::new(None);
    static READY: Condvar = Condvar::new();
    static WAKE: Condvar = Condvar::new();

    let mut guard = STATE.lock().map_err(|_| "plate lock")?;
    let st = guard.get_or_insert(State {
        size: (0, 0, false),
        png: None,
        wanted_at: Instant::now(),
        running: false,
    });
    if st.size != (w, h, window) {
        st.size = (w, h, window);
        st.png = None;
        WAKE.notify_all();
    }
    st.wanted_at = Instant::now();
    if !st.running {
        st.running = true;
        let handle = handle.clone();
        thread::Builder::new()
            .name("clockface-plate-api".into())
            .spawn(move || plate_loop(handle))
            .map_err(|e| e.to_string())?;
    }
    let deadline = Instant::now() + Duration::from_secs(120);
    while st_png_missing(&guard) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("plate not ready".into());
        }
        guard = READY.wait_timeout(guard, left).map_err(|_| "plate lock")?.0;
    }
    return Ok(guard.as_ref().and_then(|s| s.png.clone()).map(|p| p.as_ref().clone()).unwrap_or_default());

    fn st_png_missing(g: &Option<State>) -> bool {
        g.as_ref().map(|s| s.png.is_none()).unwrap_or(true)
    }

    fn plate_loop(handle: ApiHandle) {
        // Keep the kiosk smooth: lowest priority for this thread.
        #[cfg(target_os = "linux")]
        unsafe {
            extern "C" {
                fn setpriority(which: i32, who: u32, prio: i32) -> i32;
                fn gettid() -> i32;
            }
            // PRIO_PROCESS on a thread id niceness-es only that thread on Linux.
            let _ = setpriority(0, gettid() as u32, 19);
        }
        let mut raster = crate::raster::SoftwareRaster::new();
        loop {
            let (size, active) = {
                let g = STATE.lock().expect("plate state");
                let s = g.as_ref().expect("plate state");
                (s.size, s.wanted_at.elapsed() < Duration::from_secs(300))
            };
            if active {
                let started = Instant::now();
                // Render for the minute that is about to start.
                let now = Local::now() + chrono::Duration::seconds(30);
                match render_plate(&handle, &mut raster, size, now) {
                    Ok(png) => {
                        if let Ok(mut g) = STATE.lock() {
                            if let Some(s) = g.as_mut() {
                                if s.size == size {
                                    s.png = Some(Arc::new(png));
                                }
                            }
                        }
                        READY.notify_all();
                        eprintln!(
                            "clockface api: plate {}x{}{} in {:.1}s",
                            size.0,
                            size.1,
                            if size.2 { " windowed" } else { "" },
                            started.elapsed().as_secs_f32()
                        );
                    }
                    Err(err) => eprintln!("clockface api: plate: {err}"),
                }
            } else if let Ok(mut g) = STATE.lock() {
                // Idle: free the PNG and the thread; the next request restarts both.
                if let Some(s) = g.as_mut() {
                    s.running = false;
                    s.png = None;
                }
                return;
            }
            // Sleep to :40 of the next minute.
            let t = Local::now();
            let into = (t.timestamp() % 60) as u64;
            let wait = if into < 40 { 40 - into } else { 100 - into };
            // A size change wakes the loop early.
            if let Ok(g) = STATE.lock() {
                let _ = WAKE.wait_timeout(g, Duration::from_secs(wait.max(1)));
            }
        }
    }
}

fn render_plate(
    handle: &ApiHandle,
    raster: &mut crate::raster::SoftwareRaster,
    (w, h, window): (u32, u32, bool),
    now: DateTime<Local>,
) -> Result<Vec<u8>, String> {
    let snap = handle.snapshot();
    let place = snap.raw_place.clone().unwrap_or_default();
    let model = crate::kiosk::KioskModel {
        now,
        place: place.clone(),
        weather: snap
            .raw_weather
            .clone()
            .unwrap_or_else(|| WeatherReport::unavailable(&place)),
        events: snap.raw_events.clone(),
        sky: snap
            .raw_sky
            .clone()
            .unwrap_or_else(|| DaySky::builtin(now, &place)),
        status: snap.raw_status.clone().unwrap_or_else(crate::status::gather),
        // The same cached GOES SUVI frame the kiosk shows, so the TV plate has
        // the photographed sun at the Pi's size, not the plain drawn fallback.
        sun: crate::sun_image::load_cached(),
        barometer_hours: 3,
        cycles: snap.raw_cycles.clone(),
    };
    let (center, diameter) =
        crate::settings::Settings::default().placement(egui::vec2(w as f32, h as f32));
    let rgba = if window {
        raster.paint_static_windowed(w, h, center, diameter, &model)?.0
    } else {
        raster.paint_static(w, h, center, diameter, &model)?
    };
    let mut png = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    }
    Ok(png)
}

/// The backdrop image alone, cover-scaled and dimmed exactly as the plate
/// paints it, for the layer under the video. Cached per size and file time.
fn backdrop_png(w: u32, h: u32) -> Result<Vec<u8>, String> {
    type Key = (u32, u32, Option<SystemTime>);
    static CACHE: Mutex<Option<(Key, Arc<Vec<u8>>)>> = Mutex::new(None);
    let path = crate::frame::background_path().ok_or("backdrop is off")?;
    let modified = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let key = (w, h, Some(modified));
    let mut guard = CACHE.lock().map_err(|_| "backdrop lock")?;
    if let Some((k, png)) = guard.as_ref() {
        if *k == key {
            return Ok(png.as_ref().clone());
        }
    }
    let mut raster = crate::raster::SoftwareRaster::new();
    let rgba = raster.paint_with(w, h, |painter, screen| {
        crate::frame::paint_backdrop_image(painter, screen);
    })?;
    let mut png = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    }
    let png = Arc::new(png);
    *guard = Some((key, Arc::clone(&png)));
    Ok(png.as_ref().clone())
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> Result<(), String> {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}{charset}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, HEAD, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        body.len(),
        charset = if content_type.starts_with("image/") { "" } else { "; charset=utf-8" },
    );
    stream
        .write_all(header.as_bytes())
        .map_err(|e| e.to_string())?;
    if status != 204 {
        stream.write_all(body).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Background loop used by `--api-only`: refresh weather/almanac and publish.
pub fn run_api_only(
    settings: crate::settings::Settings,
    bind: SocketAddr,
) -> Result<(), String> {
    use crate::timewarp::{cached_almanac, fetch_almanac, Almanac, AlmanacSlot};
    use crate::weather::{fetch as fetch_weather, load_cache, store_cache};
    use crate::{gather_status, now_unix};

    let weather0 = load_cache(&settings.place)
        .unwrap_or_else(|| WeatherReport::unavailable(&settings.place));
    let today = Local::now();
    let initial = cached_almanac(&settings.place, today.date_naive()).unwrap_or_else(|| {
        Almanac::builtin(today, &settings.place, settings.events.as_deref())
    });
    let weather = Arc::new(Mutex::new(weather0));
    let almanac = Arc::new(Mutex::new(AlmanacSlot {
        almanac: initial,
        attempted: None,
    }));

    let snap = {
        let w = weather.lock().unwrap().clone();
        let held = almanac.lock().unwrap().almanac.clone();
        let events = if held.from_timewarp {
            held.events.clone()
        } else {
            settings.events.clone().unwrap_or_else(events::examples)
        };
        let sky = if held.from_timewarp {
            held.sky.clone()
        } else {
            DaySky::builtin(Local::now(), &settings.place)
        };
        let status = gather_status();
        ApiSnapshot::from_parts(
            Local::now(),
            &settings.place,
            &w,
            &sky,
            &events,
            held.cycles.as_ref(),
            &status,
            &settings.audio,
        )
    };
    let handle = ApiHandle::new(snap);
    spawn(bind, handle.clone(), settings.place.tz.clone())?;

    // kick initial fetches
    {
        let place = settings.place.clone();
        let slot = Arc::clone(&weather);
        thread::spawn(move || {
            if let Ok(report) = fetch_weather(&place) {
                store_cache(&report);
                *slot.lock().unwrap() = report;
            }
        });
    }
    {
        let settings = settings.clone();
        let slot = Arc::clone(&almanac);
        thread::spawn(move || {
            let a = fetch_almanac(&settings, Local::now());
            *slot.lock().unwrap() = AlmanacSlot {
                almanac: a,
                attempted: Some(Instant::now()),
            };
        });
    }

    let refresh = Duration::from_secs(u64::from(settings.refresh_minutes.max(1)) * 60);
    loop {
        thread::sleep(Duration::from_secs(1));
        let now = Local::now();
        let w = weather.lock().unwrap().clone();
        let held = almanac.lock().unwrap().almanac.clone();
        let events = if held.from_timewarp {
            held.events.clone()
        } else {
            settings.events.clone().unwrap_or_else(events::examples)
        };
        let sky = if held.from_timewarp {
            held.sky.clone()
        } else {
            DaySky::builtin(now, &settings.place)
        };
        let mut status = gather_status();
        status.alert = held.fault.clone();
        handle.publish(ApiSnapshot::from_parts(
            now,
            &settings.place,
            &w,
            &sky,
            &events,
            held.cycles.as_ref(),
            &status,
            &settings.audio,
        ));

        let stale = !w.is_fresh(now_unix(), i64::from(settings.refresh_minutes.max(1)) * 60);
        if stale {
            let place = settings.place.clone();
            let slot = Arc::clone(&weather);
            thread::spawn(move || {
                if let Ok(report) = fetch_weather(&place) {
                    store_cache(&report);
                    *slot.lock().unwrap() = report;
                }
            });
        }
        let need_almanac = {
            let slot = almanac.lock().unwrap();
            slot.attempted.map(|t| t.elapsed() > refresh).unwrap_or(true)
        };
        if need_almanac {
            let settings = settings.clone();
            let slot = Arc::clone(&almanac);
            thread::spawn(move || {
                let a = fetch_almanac(&settings, Local::now());
                *slot.lock().unwrap() = AlmanacSlot {
                    almanac: a,
                    attempted: Some(Instant::now()),
                };
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boards_have_left_calendar_and_right_forecast() {
        let place = Place::indianapolis();
        let now = Local::now();
        let weather = WeatherReport::unavailable(&place);
        let sky = DaySky::builtin(now, &place);
        let boards = BoardsDto::build(now, &weather, &sky, &[], None);
        assert_eq!(boards.left.kind, "calendar");
        assert_eq!(boards.right.kind, "forecast");
        assert!(!boards.left.heading.is_empty());
        assert!(!boards.right.heading.is_empty());
    }
}
