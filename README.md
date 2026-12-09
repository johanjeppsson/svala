# Svala

A self-hosted media server written in Rust, with native web and Android / Android TV clients.

*Svala* is Swedish for swallow — small, fast and agile.

> **Status:** early spike (milestone 0). Not ready for daily use. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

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

## Trying the spike

Requires Rust (stable) and `ffmpeg`/`ffprobe` on the PATH.

Requires Node.js 22+ to build the web app, which is embedded in the server binary.

```sh
(cd web && npm ci && npm run build)
cargo build --release
# Scan (incremental; re-run any time)
./target/release/svala-server scan --tv /path/to/TV --movies /path/to/Movies
# Dry-run: how would a client play the library, and why?
./target/release/svala-server report chrome
./target/release/svala-server report android-tv
# Serve the API and a minimal web player
./target/release/svala-server serve --listen 0.0.0.0:8580
```

Libraries can also be added through the API (`POST /api/v1/libraries`); the server then rescans
them on a schedule (hourly by default) and on demand. A folder that suddenly looks empty (e.g. an
unmounted network share) fails the scan instead of removing the library's contents.

## Running it for real

`scripts/deploy.sh` builds the server and the Android apps from a checkout and installs them as a
systemd user service (`contrib/svala.service`). Everything lives in `~/.local/share/svala`:

- `svala.db`, the database, with a copy made every day into `backups/` (the last 7 are kept; the
  admin dashboard shows the latest). To restore one, stop the service and copy it over `svala.db`.
- `cache/`: artwork, extracted subtitles. Safe to delete; it's rebuilt.
- `apps/`: the Android apps. Installed apps check here and offer updates on their Home screen, so
  new versions arrive without an app store. The dashboard links them for a first install.

Re-run `scripts/deploy.sh` to update. Run `loginctl enable-linger $USER` once so the service starts
at boot and keeps running after you log out.

## API

Everything (web UI, Android apps, third-party clients) uses the same versioned HTTP API under
`/api/v1`. Conventions are in [docs/API.md](docs/API.md); the OpenAPI spec is
[docs/openapi.json](docs/openapi.json) and is also served at `/api/v1/openapi.json`.

## Development

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
SVALA_REQUIRE_FFMPEG=1 cargo test --all-targets   # end-to-end tests need ffmpeg with libx264
SVALA_SPEED=1 cargo test --release --test speed -- --nocapture   # speed budgets (CI runs this too)
cargo run -q -- openapi > docs/openapi.json         # after changing the API
```

Web app (`web/`, Svelte + TypeScript). Its API types are generated from `docs/openapi.json`, so
`npm run check` fails when the UI and the API disagree.

```sh
cd web
npm ci
npm run dev      # hot-reloading UI on :5173, API calls proxied to SVALA_SERVER (default 127.0.0.1:8580)
npm run check    # type-check against the API spec
npm run build    # web/dist, embedded by the next cargo build
```

Android TV app: see [`android/README.md`](android/README.md).

Clients share one look and stay feature-aligned: colors and sizes come from
[`design/tokens.json`](design/tokens.json) (`node design/gen.mjs` regenerates each client's
copy), and [`docs/clients.md`](docs/clients.md) tracks which client has what.

CI runs the same checks on every pull request; PRs merge automatically once CI passes.

## Licence

[AGPL-3.0-or-later](LICENSE).
