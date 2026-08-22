# Node reference app ↔ Rust implementation

Reference: [`examples/niimblue`](../examples/niimblue) — the NiimBlue Svelte web
app (browser + `@mmote/niimbluelib` printer SDK). This table maps its feature
surface to niimblue-rs. **Nothing was ported mechanically**; protocol behavior
was re-derived from the reference implementation and rebuilt in Rust with a
different architecture (async single-runtime, no browser DOM dependencies).

## Feature mapping

| Reference (Svelte / NiimBlueLib) | niimblue-rs equivalent | Notes |
| --- | --- | --- |
| Web Bluetooth connection | `PrinterCore` + `transport/ble.rs` (btleplug) | Desktop app; no browser permission dance |
| Web Serial connection | `transport/serial.rs` (serialport) | USB CDC devices |
| NiimBlueLib protocol engine | `printer/packet.rs` + `printer/core.rs` | Same frame format `55 55 cmd len payload xor aa aa`, own streaming parser |
| Print tasks (versions per model) | `printer/task.rs` `PrintTaskKind`: D11V1, D110, D110MV4, B1, B21V1, B21L2B, H1S | Re-implemented packet layouts incl. label type, quantity, density/speed |
| Device info / heartbeat | `DeviceStatus`, heartbeat parse (`core.rs`) | Battery, lid, paper inserted, check lines/status polling |
| `encodeCanvas` / `canvasToRow` | `image/raster.rs` (`encode`) | GPU/fabric canvas replaced by a plain byte canvas; pure function, testable |
| Dither algorithms (threshold, dither, bayer2/4/8, floyd_steinberg, jjn, stucki) | `image/dither.rs` | Same set, incl. Atkinson as the "dither" default |
| Post-process preview | GPUI print tab shows a preview of the label | Rendered locally, no canvas element |
| Text objects | `Content::Text` (`image/text.rs`, fontdb/ab_glyph) | mm font size, bold, uppercase, family selection |
| Image objects | `Content::Image` (PNG/JPEG/BMP, fit/stretch) | |
| QR codes | `Content::Qr` (qrcode crate) | Quiet zone, error level, size |
| 1D barcodes | `Content::Barcode` (barcoders crate): Code 128 / Code 39 / EAN-13 | Code 128 charset selection handled internally |
| Shape objects (rectangle/line/circle) | not implemented | Plane: unused by the common use case |
| PDF import | not implemented | |
| ArUco codes | not implemented | |
| CSV variable data / automation | not implemented | |
| Label templates library (save/import/export JSON) | config snapshot in `config.toml` (paper + params), no document library | UI redesign: single paper preset + params persisted |
| Label preview dialog | print tab preview | |
| Param lock / print task testing | not exposed | Protocol-level task selection is automatic per model |
| Standalone apps (Capacitor Android, Tauri Windows) | single native desktop binary | GPUI desktop build is the deployment story |
| Web app in browser | **HTTP server** + permissive CORS | New capability: any device can print via REST API — replaces the browser UI as the "remote surface" |
| Check lines (B21) | `raster` Check mode + `task` check-line packets | Row-based every 200 rows |

## What was redesigned (not ported)

1. **No browser stack.** The reference is a Svelte canvas editor; here the
   content model is a serializable enum (`Content`) rendered into a plain
   grayscale buffer. Layout of the UI is completely different (device / print /
   server tabs vs. designer canvas).
2. **Single runtime, no threads syncing state.** One tokio runtime drives the
   printer core loop, job worker and HTTP server; GPUI only polls snapshots.
3. **Job queue with status progress** — first-class in the app and exposed over
   HTTP (`/api/jobs`), the reference app prints from the browser session in a
   single shot.
4. **Quantities wired per task model** — B21-family sequences loop per copy;
   other tasks encode quantity into the page-size/quantity packets and run once
   (a nuance beyond a naive port, see `PagePlan::loop_per_copy`).
5. **Counts per printhead third** for split-count printers, with automatic
   fallback to total counts for wide rows.

## Deliberate cuts

- PDF/ArUco/shapes/CSV: not covered by the core "paper + text/image/qr/barcode"
  printing flow that this project targets.
- Firmware updater, RFID tag browsing/label switching: not included.
- The HTTP server requires a trusted LAN (no authentication) — the desktop UI
  remains the local control surface.

## Artifacts

- Architecture: [`ARCHITECTURE.md`](ARCHITECTURE.md)
- HTTP API reference: [`HTTP-API.md`](HTTP-API.md)
