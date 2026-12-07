# Svala HTTP API conventions

The API is the product boundary: the web UI, the Android/Android TV apps and any third-party client
all use the same public API. These conventions apply to every endpoint.

The machine-readable contract is [`openapi.json`](openapi.json), generated from the code and served
at `GET /api/v1/openapi.json`. CI fails if the committed spec is out of date, so every API change is
visible in the pull request diff. Regenerate it with:

```sh
cargo run -q -- openapi > docs/openapi.json
```

## Versioning

- All endpoints live under `/api/v1`.
- Within v1, changes are **additive only**: new endpoints, new optional request fields, new response
  fields. Clients must ignore unknown response fields and unknown enum values.
- Removing or renaming anything, or changing a field's meaning, requires `/api/v2`.

## Resources and URLs

- Plural nouns, lowercase, hyphenated: `/series`, `/movies`, `/items/{id}/playback-plan`.
- `items` is the generic resource for anything playable (movies, episodes). Type-specific
  collections (`/series`, `/movies`) are browse entry points.
- Server administration lives under `/system` (`/system/settings`, `/system/jobs`, `/system/info`).
- IDs are integers, opaque to clients (don't derive meaning from them).

## Methods

| Method | Use |
|---|---|
| `GET` | Read. Never changes state. |
| `POST` | Create, or compute something that needs a request body (e.g. a playback plan from client capabilities). |
| `PATCH` | Partial update: only fields present in the body change. |
| `PUT` | Full replacement (rare). |
| `DELETE` | Remove. |

## JSON

- Field names are `snake_case`. Enum values are `snake_case` strings.
- Units are in field names: `duration_seconds`, `size_bytes`, `start_seconds`.
- Timestamps are RFC 3339 in UTC (`2026-12-07T10:00:00Z`).
- Fields are always present; missing values are `null` (not omitted).

## Lists

List endpoints return an envelope, so pagination and totals can be added without breaking clients:

```json
{ "items": [ ... ], "total": 43 }
```

Paginated lists accept `?offset=0&limit=100` (default limit 100, maximum 500).

## Errors

Errors use [RFC 9457 problem details](https://www.rfc-editor.org/rfc/rfc9457) with content type
`application/problem+json`, plus a stable machine-readable `code`:

```json
{
  "type": "about:blank",
  "title": "Not Found",
  "status": 404,
  "detail": "Item 123 does not exist.",
  "code": "not_found"
}
```

Clients branch on `code`, never on `detail` (which is for humans and may change).

| Status | `code` | When |
|---|---|---|
| 400 | `bad_request` | Malformed request or invalid parameter |
| 401 | `unauthorized` | Missing or invalid credentials |
| 403 | `forbidden` | Authenticated but not allowed |
| 404 | `not_found` | Resource doesn't exist (or isn't visible to the caller) |
| 409 | `conflict` | State conflict (e.g. duplicate name) |
| 422 | `unprocessable` | Request is valid but can't be fulfilled (e.g. file couldn't be probed) |
| 503 | `busy` | A capacity limit was hit (e.g. too many transcodes); retry later |
| 500 | `internal` | Bug or unexpected failure |

## Media endpoints

Binary and streaming endpoints (`/file`, `/stream`, `/subtitles/...`) return media types rather than
JSON, but use the same problem-details format for errors. Clients don't build these URLs themselves:
they come from the playback plan.

## Authentication

Not yet implemented. It will use bearer session tokens (`Authorization: Bearer ...`), with an
HTTP-only cookie as an alternative for the web UI.
