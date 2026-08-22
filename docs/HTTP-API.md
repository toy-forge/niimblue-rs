# HTTP API

The embedded HTTP server exposes the print functionality of the desktop app to
other devices on the same network. Start it from the **Server** tab in the UI
or set `server.auto_start = true` in `config.toml`.

Base URL: `http://<host>:<port>` (the UI shows the reachable URLs). CORS is
permissive, so browser-based tools can call it directly.

> **The server does not read the application config.** The UI is the one that
> configures it (host/port at start, persisted to `config.toml`), and every
> print request carries the label geometry it wants. The server is therefore
> stateless with respect to the app's paper/params settings.

All handlers return JSON. Errors use the shape:

```json
{ "error": "human readable message", "status": 400 }
```

| Endpoint | Method | Purpose |
| --- | --- | --- |
| `/api/info` | GET | Connected device snapshot |
| `/api/config` | GET | Supported paper sizes |
| `/api/print` | POST | Queue a print job |
| `/api/jobs` | GET | All jobs, newest first |
| `/api/jobs/{id}` | GET | One job's status |
| `/api/jobs/{id}/cancel` | POST | Cancel a queued/printing job |

## GET /api/info

```json
{
  "device": {
    "name": "NIIMBOT D110",
    "model": "D110",
    "status": "connected",        // disconnected | connecting | connected | error
    "transport": "bt",            // bt | serial
    "battery": 3,                 // null when unknown (0-100 or 0-4 by firmware)
    "model_id": 2304
  }
}
```

## GET /api/config

The protocol presets the printer models support (not the app's current config):

```json
{
  "paper_sizes": [
    { "width": 40, "height": 12, "direction": "left" },
    { "width": 50, "height": 30, "direction": "left" }
  ]
}
```

## POST /api/print

Queues a job and returns its id. The label is rasterized with the geometry
given in the request itself.

Request body:

| Field | Type | Notes |
| --- | --- | --- |
| `content` | object | see below |
| `params` | object, optional | `{ "density": 3, "speed": 1, "quantity": 1, "post_process": "dither" }` |
| `label` | object, required | `{ "width_mm": 50.0, "height_mm": 30.0, "direction": "left", "dpmm": 8.0 }` — paper size in mm, print direction (`left` \| `top`), dots per mm (203 dpi → 8.0, 300 dpi → 11.81 as `dpi / 25.4`) |

`content.type` is one of `text`, `image`, `qr`, `barcode`, `empty` (defaults via
`#[serde(default)]` on the nested structs, so only the marked fields are
required).

**text**

```json
{ "type": "text", "text": "hello", "size_mm": 4.0, "family": "", "bold": false, "uppercase": false }
```

**image** — encoded file bytes (PNG/JPEG/BMP)

```json
{ "type": "image", "data": ["base64-decoded bytes..."], "fit": "fit" }
```

**qr**

```json
{ "type": "qr", "data": "https://example.com", "size_mm": 20.0, "margin_mm": 2.0, "error_level": "m" }
```

**barcode** — `kind` is `code128` | `code39` | `ean13`

```json
{ "type": "barcode", "data": "NIIMBOT-TEST", "kind": "code128", "height_mm": 10.0, "module_mm": 0.25 }
```

Response:

```json
{ "job_id": "f2e4…", "status": "queued" }
```

Errors: `400` invalid content/params or the printer is not connected (job
queue rejects), empty text, bad barcode data, unreadable image bytes.

## GET /api/jobs

```json
[
  {
    "id": "f2e4…",
    "status": "printing",          // queued | printing | feeding | done | failed | cancelled
    "progress": 0.5,
    "pages_done": 2,
    "quantity": 4,
    "created_at": 1750000000,
    "started_at": 1750000001,
    "finished_at": null,
    "error": null
  }
]
```

Newest first.

## GET /api/jobs/{id}

One job object as above, or `404` when unknown.

## POST /api/jobs/{id}/cancel

```json
{ "job_id": "f2e4…", "status": "cancelled" }
```

Cancellation applies to queued and printing jobs; a finished job is left
unchanged.

## Examples

```sh
# print a text label on a 50x30 mm paper (203 dpi → dpmm 8.0)
curl -X POST http://192.168.1.20:8080/api/print \
  -H 'content-type: application/json' \
  -d '{"content":{"type":"text","text":"hello","size_mm":4.0},
       "params":{"density":3,"speed":1,"quantity":2},
       "label":{"width_mm":50.0,"height_mm":30.0,"direction":"left","dpmm":8.0}}'

# print a QR code on the same label
curl -X POST http://192.168.1.20:8080/api/print \
  -H 'content-type: application/json' \
  -d '{"content":{"type":"qr","data":"https://example.com","size_mm":20},
       "label":{"width_mm":50.0,"height_mm":30.0,"direction":"left","dpmm":8.0}}'

# follow the job
curl http://192.168.1.20:8080/api/jobs/<id>
```

## Security notes

The server binds on `0.0.0.0` by default and has permissive CORS — it is meant
for trusted LANs. It performs no authentication; do not expose it to the
internet. For hostile networks, bind `host = "127.0.0.1"` and use the UI only.
