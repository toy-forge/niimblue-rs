# niimblue-rs

NIIMBOT label printer **desktop app** written in Rust, with an **HTTP server** so
other devices (phones, tablets, other computers) can print via the network.

A standalone re-implementation of the core functionality of
[`examples/niimblue`](examples/niimblue) (the NiimBlue web app). The Node/Svelte
app remains the protocol reference only — this project is an independent Rust
implementation and does not share code with it.

- Native desktop UI built with [GPUI](https://github.com/zed-industries/zed)
  (Zed's framework) + `gpui-component`
- NIIMBOT printer protocol implemented from scratch (`crates/niimblue-core/src/printer`)
- Bluetooth LE (`btleplug`) and USB serial (`serialport`) transports
- An embedded HTTP API (axum) for network printing
- Purely local: nothing is sent anywhere, no cloud, no account

## Features

| Area | What you get |
| --- | --- |
| Printers | D11, D110, D110MV4, B1, B21, H1S wiring (print tasks see `crates/niimblue-core/src/printer/task.rs`) |
| Transports | Bluetooth LE, USB serial CDC, in-process mock (test infra) |
| Label content | Text (system fonts via `fontdb`/`ab_glyph`), image files (PNG/JPEG/BMP), QR codes, 1D barcodes (Code 128 / Code 39 / EAN-13) |
| Post-processing | Threshold, Atkinson dither, Bayer 2/4/8, Floyd–Steinberg, JJN, Stucki |
| Label geometry | mm-based presets (40×12, 50×30, …), print direction (Left/Top), density/speed/quantity |
| Job queue | FIFO queue, per-job status tracking, cancellation, history list |
| HTTP server | Start/stop from the UI, permissive CORS for device → app printing, documented API (see `docs/HTTP-API.md`) |

Not implemented (plane: see `docs/FEATURE-MAP.md`): PDF import, ArUco codes,
shapes (rectangle/line/circle), CSV variables, label templates library,
firmware updates.

## Building and running

Requirements: a Rust toolchain (1.97+), Linux/Windows/macOS. On Linux you may
need the usual GPUI/X11 dev packages (GL, X11, Wayland).

```sh
cargo run --release
```

The app window opens with three tabs:

1. **Device** — pick a transport (`Bluetooth` / `Serial` / `Mock`), connect,
   see device info, battery, paper state.
2. **Print** — pick paper size and content (text / image / QR / barcode),
   post-process algorithm, density/speed/quantity, preview + print.
3. **Server** — start/stop the HTTP server, see the URLs to use from other
   devices.

The **Mock** transport explains itself: it fakes a printer locally and is used
by the integration tests (and is handy for trying the app without hardware).

## Configuration

`config.toml` lives in the platform config dir:

- macOS: `~/Library/Application Support/niimblue-rs/config.toml`
- Windows: `%APPDATA%/niimblue/config.toml`
- Linux: `$XDG_CONFIG_HOME/niimblue-rs/config.toml` (default `~/.config/niimblue-rs`)

Defaults are applied for anything missing, so a partial file is fine:

```toml
[server]
host = "0.0.0.0"
port = 8080
auto_start = false

[printer]
paper_width_mm = 50
paper_height_mm = 30
print_direction = "left"   # "left" | "top"
density = 3
speed = 1
```

## HTTP API

The server is started from the UI (Server tab) or by `auto_start = true`.
Other devices print by POSTing labels. The server keeps no app config — each
print request carries the label geometry itself:

```sh
# print "hello" on a 50x30 mm label (203 dpi → dpmm 8.0), 2 copies
curl -X POST http://<pc>:8080/api/print -H 'content-type: application/json' \
  -d '{"content":{"type":"text","text":"hello","size_mm":4.0},
       "params":{"quantity":2,"density":3,"speed":1},
       "label":{"width_mm":50.0,"height_mm":30.0,"direction":"left","dpmm":8.0}}'
```

Full reference (endpoints, payloads, error format): [`docs/HTTP-API.md`](docs/HTTP-API.md).

## Documentation

- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — how the app is layered, the
  runtime model, the print pipeline, and how it maps to the printer protocol.
- [`docs/HTTP-API.md`](docs/HTTP-API.md) — HTTP API reference.
- [`docs/FEATURE-MAP.md`](docs/FEATURE-MAP.md) — reference app vs. this project:
  what was ported, what was re-designed, what was dropped.

## Workspace layout

The code is split into crates so UI / printer core / HTTP server stay
independent (dependency arrows point one way: `server → core`,
`ui → core + server`, binary → everything):

```
crates/niimblue-core/   printer protocol, transports, label rendering, job
                        queue, shared AppState — no axum, no gpui
crates/niimblue-server/ HTTP API (axum) — talks to core only
crates/niimblue-ui/     GPUI desktop pages — talks to core + server
src/                    binary: config → runtime → services → window
```

## Development

```sh
cargo fmt --all                 # formatting
cargo check --all-targets
cargo clippy --workspace --all-targets
cargo test --workspace          # 38 tests in niimblue-core (mock printer flow)
```

## License

GPL-2.0-or-later (matching the reference app).
