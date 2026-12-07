# Svala architecture

Status: draft. This document captures design principles and the planned milestones. It will change as the spikes teach us things.

## Design principles

1. **Never stall playback.** All background work (scans, probes, image extraction, OCR, AI) runs through one job queue with priorities and bounded concurrency. Playback requests are never queued behind it.
2. **Explain every decision.** The playback planner returns a plan *and* the reasons for it. The reasons are shown in the clients.
3. **Clients report what they can play.** Capabilities come from the client at runtime (browser `MediaCapabilities`/`MediaSource.isTypeSupported`, Android `MediaCodecList`), not from hand-maintained device profiles.
4. **Cheapest path first.** Direct play → remux → audio-only transcode → full transcode.
5. **Text subtitles never force a transcode.** They are delivered as side-loaded tracks.
6. **Local data is authoritative.** NFO files and manual overrides win; scrapers only fill gaps.
7. **CPU-only is the baseline.** Every feature works on a modest always-on box. GPU machines are optional workers that make things faster or better, never required.
8. **AI chooses, it does not invent.** Models select among candidates retrieved from real metadata sources and report a confidence; low confidence goes to a human review queue.

## Components

```
                ┌────────────── clients ───────────────┐
                │  Web (TypeScript)   Android/TV (Kotlin│
                │  hls.js, libass-wasm  Compose, Media3)│
                └───────────────┬──────────────────────┘
                                │ HTTP/JSON (OpenAPI) + HLS / range requests
┌───────────────────────────────┴───────────────────────────────┐
│ svala-server (Rust, axum/tokio)                               │
│                                                               │
│  API ── auth/profiles ── playback planner ── stream/HLS       │
│   │                            │                  │           │
│   │                      ffmpeg supervisor (child processes,  │
│   │                      nice'd, timeouts, kill on disconnect)│
│   │                                                           │
│  library ── scanner/watcher ── metadata (NFO, TMDB, TVDB, ...)│
│   │                                                           │
│  job queue (priorities, per-class concurrency, CPU/GPU tags)  │
│   │                                                           │
│  SQLite (WAL)                                                 │
└───────┬───────────────────────────────────────────────────────┘
        │ pull-based job protocol
┌───────┴─────────────┐
│ optional workers    │  e.g. a GPU box: larger LLM, Whisper,
│ (svala-worker)      │  vision models, hardware transcode
└─────────────────────┘
```

### Server crates (initial sketch)

| Crate | Responsibility |
|---|---|
| `svala-server` | Binary: config, HTTP API, wiring |
| `svala-core` | Domain model: libraries, items, files, streams, users |
| `svala-db` | SQLite schema and queries (sqlx), migrations |
| `svala-scan` | File watching, incremental scanning, ffprobe, filename parsing |
| `svala-meta` | NFO reader, metadata providers, identification pipeline |
| `svala-play` | Playback planner (pure), ffmpeg command building, HLS session management |
| `svala-subs` | Subtitle conversion (SRT/ASS → WebVTT), search providers, sync (alass), OCR |
| `svala-jobs` | Job queue and worker protocol |

The playback planner is a pure function `(media info, client capabilities, user limits) → PlaybackPlan { steps, reasons }`, so it is trivially unit-testable and can power a dry-run report ("for Chrome: N% direct play, M% audio-only transcode, …").

### Clients

- **Web:** TypeScript SPA (SvelteKit or Solid — decide in milestone 3). Native `<video>` for direct play, hls.js for HLS, libass compiled to WebAssembly for styled ASS subtitles.
- **Android / Android TV:** Kotlin, Jetpack Compose (Compose for TV on the TV side), Media3/ExoPlayer. ExoPlayer plays MKV, HEVC, AC3/EAC3, PGS and ASS natively, so most content direct-plays.
- API clients for both are generated from the server's OpenAPI spec.

## Playback

Decision ladder per media file, evaluated against the requesting client's capabilities:

1. **Direct play** — container, video, audio and the chosen subtitle are all supported. Served with HTTP range requests.
2. **Remux** — streams supported but container isn't (e.g. MKV in a browser). Copy streams into fMP4/HLS.
3. **Audio-only transcode** — video supported, audio isn't (typical: AC3/EAC3/DTS in browsers). Copy video, transcode audio to AAC.
4. **Full transcode** — video unsupported or over the bandwidth cap. Software x264 by default; VAAPI/QSV/NVENC when available.

Subtitles:
- Text (SRT, mov_text, WebVTT, ASS) → delivered as separate tracks; ASS is passed through to clients that can render it.
- Image (PGS, VobSub) → native on Android; for browsers, OCR to text as a background job. Burn-in only as an explicit last resort.

## Identification pipeline

1. Existing NFO IDs (tmdb/tvdb/imdb) → done.
2. Filename/folder parsing (title, year, SxxEyy, release-group noise removal).
3. Candidate retrieval from TMDB/TVDB/TVmaze using several title variants and languages (e.g. Swedish and English titles).
4. If ambiguous: LLM ranker (local, small quantized model via llama.cpp on CPU by default; larger model on a GPU worker when available; optional cloud model, off by default). Input: path, siblings, durations, embedded tags, candidate list. Output: structured choice + confidence + reason.
5. Optional extra signals: transcript of the first minutes (Whisper), title-card OCR/vision (GPU worker only), episode duration matching.
6. Below threshold → review queue in the UI.
7. Nothing found → local-only item with editable metadata.

## Users and profiles

- Users with optional PIN.
- Per-user library access and maximum content rating.
- Per-user watch state, resume points and "next up".

## Milestones

| # | Milestone | Outcome |
|---|---|---|
| 0 | **Spike** | Scan a folder, parse NFO, store in SQLite, playback planner with reasons, direct play + audio-only transcode in a minimal web page |
| 1 | Server core | Library model (movies, series, seasons, episodes), incremental scanner + watcher, OpenAPI, users/profiles, watch state |
| 2 | Playback engine | Client capability reporting, full planner, HLS with seeking, hardware acceleration, side-loaded subtitles, job/ffmpeg supervision page |
| 3 | Web client MVP | Browse, play, resume, profile switcher, "why this playback mode" panel |
| 4 | Android TV client MVP | Compose for TV + Media3: browse, play, resume, progress reporting |
| 5 | Metadata | TMDB/TVDB providers, artwork, identification pipeline with local LLM, review queue |
| 6 | Subtitles | Search/download, alass sync, PGS OCR, Whisper fallback |
| 7 | Polish | Multiple versions, trickplay, intro/credits detection, phone layout, Sonarr/Radarr webhooks, Jellyfin watch-history import |

## Out of scope (for now)

Music, books, live TV/DVR, plugins, federation/sharing between servers.
