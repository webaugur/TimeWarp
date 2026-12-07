# clockface JSON API

## Run (Tower test)
```
./clockface/target/release/clockface --api-only --api-bind 0.0.0.0:8080 --no-audio
```

## Endpoints (GET, CORS *)
- `/api/v1/health` — ok, version, uptime
- `/api/v1/time` — unix_ms, iso_local, timezone, utc_offset_minutes, mono_ms, time_source, sync, power
- `/api/v1/state` — time + place + weather + sky + events + boards + chime + status
- `/api/v1/boards` — left (calendar) / right (forecast+sky)
- `/api/v1/weather` `/api/v1/sky` `/api/v1/mural` `/api/v1/events` `/api/v1/chime`

## Pi deploy (David)
clockface is already `/usr/local/bin/clockface` with config `~/.config/clockface/clockface.toml`.
1. Copy release binary from this worktree to the Pi (or build there).
2. Add to the autostart/service command line: `--api-bind 0.0.0.0:8080`
   (GUI kiosk can keep running; API is a background thread.)
3. Open firewall if any: TCP 8080 on LAN.

## NTP note (not configured)
To make the Pi an NTP server for the LAN with chrony: install chrony, keep
existing upstream sources, add `allow 10.0.0.0/24` (or your LAN), restart chrony.
Clients: `server clock.local iburst` or the Pi IP. RTC/GPS/PPS would feed chrony
later; API already reserves `time_source` / `sync` / `power` fields.
