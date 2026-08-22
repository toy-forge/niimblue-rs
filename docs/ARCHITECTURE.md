# Architecture

niimblue-rs is a single binary with three client-facing surfaces: a GPUI desktop
window, an HTTP API, and the printer itself. Everything is packaged into one
process; only one tokio runtime is created, and the GPUI main thread is the only
UI thread.

```
        ┌─────────────────────────────────────────────────────────┐
        │                        main.rs                          │
        │   load config → build AppState → start runtime → gpui  │
        └────────────────────────────┬────────────────────────────┘
                                     │
   ┌─────────────────────────────────┼────────────────────────────┐
   │                                 │                            │
   ▼                                 ▼                            ▼
┌─────────────┐              ┌──────────────┐            ┌─────────────┐
│ PrinterCore │◄── queue ────│  JobQueue    │◄──queue───│  HttpServer │
│ (core loop) │              │  (worker)    │            │   (axum)    │
└──────┬──────┘              └──────┬───────┘            └──────┬──────┘
       │                            │                            │
       │ transport ▲                │                            │
       ▼           │ serialize      │                            │
  ┌──────────┐  ┌─────┐             │                            │
  │ BLE/Serial│  │mock │             │               ServerState   │
  └──────────┘  └─────┘             │         (printer + jobs only) │
                                  AppState ◄───────────────────────┘
                                   (Arc<RwLock> pairs)     ▲
                                                            │ 800 ms poll
                                 ┌──────────────────────── │ ──────┐
                                 │                         ▼       │
                                 │          ┌───────────────────┐  │
                                 │          │   GPUI main thread│  │
                                 │          │  niimblue-ui (tabs)│  │
                                 │          └───────────────────┘  │
                                 │          config: UI is the only  │
                                 │          writer; server reads none│
                                 └────────────────────────────────┘
```

## Crates and modules

| Crate | Module | Responsibility |
| --- | --- | --- |
| `niimblue-core` | `error.rs` | Unified `Error` / `Result` (`thiserror`). |
| | `config.rs` | TOML config, platform config dir, serde defaults for partial files. |
| | `model.rs` | Data model: connection state, device info, heartbeat, paper sizes, print params, `PostProcess` variants. |
| | `jobs.rs` | `PrintRequest` → `JobQueue` (FIFO, status, cancel, history). |
| | `state.rs` | `AppState` — the shared composition root (config, printer handle, job queue, runtime handle) used by both the server and the UI. |
| | `image/` | Label rendering pipeline (see below). |
| | `printer/` | Protocol: packet framing, device model registry, per-task print sequences, core loop, transports. |
| `niimblue-server` | `lib.rs` | axum HTTP server: info/config/print/jobs endpoints, CORS, graceful shutdown. **Config-free**: it never reads `Config` — bind host/port come from the caller, and `/api/print` requests carry their own label geometry. |
| `niimblue-ui` | `lib.rs` | GPUI user interface (device / print / server tabs). |
| `niimblue-rs` (bin) | `app.rs` / `main.rs` | Composition root: config → tokio runtime → printer core → job queue → HTTP server → GPUI window. |

Dependency directions (no cycles): `niimblue-server → niimblue-core`,
`niimblue-ui → niimblue-core + niimblue-server`, binary → all three.

## Concurrency model

One `tokio` runtime ([`src/app.rs`](../src/app.rs)) hosts:

- the **PrinterCore** event loop — owns the transport, drives the request/
  response state machine for each command, holds the printer state (`DeviceStatus`);
- the **job worker** — takes `PrintRequest`s from the queue and spawns one job
  task at a time (serial printing). The task renders the label (font
  rasterization, dithering, encoding — synchronous CPU work inside the async
  task: only one job runs at a time), hands the result to the core through
  `PrinterHandle`, waits for completion, and marks the job finished/failed;
- the **HTTP server** task (axum `serve`), with a watch-channel driven graceful
  shutdown.

The GPUI main thread never touches the printer directly. It reads snapshots from
`Arc<RwLock<DeviceStatus>>` and the job list on an 800 ms tick, and sends
commands (`connect`, `disconnect`, `cancel`, `queue-jobs`) through channels /
handles. The HTTP handlers likewise only go through `JobQueue` and the
`PrinterHandle` — never the core loop directly, and never the app `Config` (the
server's `ServerState` is only `{printer, jobs, runtime}`; the UI owns the
config write path and hands the server nothing but host/port at `start()`).

## Print pipeline

```
Content ──► draw_content ──► Canvas (grayscale, 1 byte/pixel)
(TXT/IMG/QR/  │   text: fontdb+ab_glyph
 BARCODE)     │   qr: qrcode crate (solid modules)
              │   barcode: barcoders crate (Code128/39, EAN-13)
              ▼
        dither::apply  (threshold / dither / bayer2/4/8 / FS / JJN / Stucki)
              ▼
        raster::encode  (bitmap → RowParts [void|pixels|check])
              ▼
        task::image_packets  (RowParts → protocol row packets,
                              counts per printhead third)
              ▼
        PrintTask::init_packets  (+ label type, quantity, speed, density…)
              ▼
        PrinterCore.execute_print  (packets, per-copy loop, status polling)
```

Key design decisions, compared to the Node reference:

- **One-byte-per-pixel canvas, then pack.** The Node app's fabric/canvas
  pipeline is browser-specific; here `Canvas` is a plain `Vec<u8>` and
  `raster::encode` does the 1-bit packing (MSB first), run-length merging of
  identical rows, and the `Check` line injection, mirroring `encodeCanvas` +
  `canvasToRow` conceptually but as pure Rust with no DOM.
- **Row part model.** Rows are emitted as `Void`/`Pixels`/`Check` parts.
  Runs longer than 255 rows are split into consecutive parts because the repeat
  count occupies one protocol byte.
- **Split black-pixel counts.** D110-family rows carry one count byte per
  printhead third (chunk = head/8/3); rows wider than 3 chunks fall back to
  `[0, lo, hi]` total counts, like the reference driver. B21-family wire counts
  as totals.
- **Per-copy loop only where the protocol says so.** B21-family tasks have no
  quantity field, so the task sequence repeats once per copy
  (`PagePlan.loop_per_copy`). All other tasks encode quantity into their
  sequence and run once — a deliberate fix over a naive port.

## Printer protocol layer

`crates/niimblue-core/src/printer/packet.rs` implements the NIIMBOT frame format
`55 55 [CMD] [LEN] [PAYLOAD] [XOR] AA AA` with:

- a streaming `FrameParser` (resyncs on garbage, rejects oversized payloads);
- `req`/`resp` command tables and `label_type` values used by the task drivers;
- frame helpers (heartbeat, device info, echo/mandatory commands).

`crates/niimblue-core/src/printer/model_meta.rs` is the device registry: model ids, dpi,
printhead pixels, default density/speed/paper size, and the `PrintTaskKind`
selection table. `crates/niimblue-core/src/printer/task.rs` contains one `init_packets` per
`PrintTaskKind` (D11 V1, D110, D110MV4, B1, B21 V1, B21 L2B, H1S) plus the
image row packet generation.

`PrinterCore` (core.rs) is the state machine: connect → negotiate → poll
heartbeat/status → execute print → report errors, with a `force_disconnect`
path and timeouts per command. `cancel()` interrupts the current label loop
between packets.

Transports (`crates/niimblue-core/src/printer/transport/`) implement a common `Transport` trait;
`btleplug` and `serialport` are the production transports, `mock` is a
test-only in-process printer simulator.

## HTTP server

See [`HTTP-API.md`](HTTP-API.md). The server is deliberately **config-free**:
its state is only `{printer, jobs, runtime}`. The UI (or the binary at
`auto_start`, reading the config file it owns) starts it with explicit
`start(host, port)`, and every `POST /api/print` request carries the `label`
geometry it wants — the server keeps no knowledge of the app's paper/params
settings. Print requests enqueue into the same `JobQueue` the UI's "Print"
button uses, so UI and network printing share one path. CORS is permissive and
binding defaults to `0.0.0.0`; keep your LAN trusted.

## Tests

`cargo test` covers: packet framing (split chunks, resync, oversized payloads),
model id parsing, config merge, image pipeline (dithering bounds, raster
orientation/rows, QR/barcode rendering), task packet layouts, plus integration
tests that run a full connect→negotiate→heartbeat→print flow against the mock
printer transport.
