# Svala

A self-hosted media server written in Rust, with native web and Android / Android TV clients.

*Svala* is Swedish for swallow — small, fast and agile.

> **Status:** early design. Nothing usable yet. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Goals

- **Stable and predictable.** Background work is bounded and visible; the server never stalls playback because a scan or thumbnail job is running.
- **Transparent playback.** Every play decision (direct play, remux, audio-only transcode, full transcode) comes with a human-readable reason. Few settings, sensible defaults.
- **Subtitles that just work.** Text subtitles never force a transcode. Search, download and auto-sync subtitles from the player.
- **Better identification.** Local metadata first, then online lookups, with an optional local LLM to resolve ambiguous or non-English titles — always choosing among real candidates, never inventing IDs.
- **Profiles.** Separate users with per-library access and rating limits, e.g. adult and kids profiles.
- **Modern clients.** A fresh web UI and a native Android / Android TV app built on Media3.
- **Runs on modest hardware.** Every feature works CPU-only; a GPU machine can optionally join as a worker to speed things up.

## Scope (initially)

Movies and TV series. Music, books and live TV are out of scope for now.

## Licence

[AGPL-3.0-or-later](LICENSE).
