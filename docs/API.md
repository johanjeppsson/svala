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
- The signed-in user's own state lives under `/me` (`/me/continue-watching`, `/me/items/{id}/progress`).
  Shared resources embed the caller's view of them, e.g. `user_data` on items.
- IDs are integers, opaque to clients (don't derive meaning from them).

## Methods

| Method | Use |
|---|---|
| `GET` | Read. Never changes state. |
| `POST` | Create, or compute something that needs a request body (e.g. a playback plan from client capabilities). |
| `PATCH` | Partial update: only fields present in the body change. |
| `PUT` | Full replacement (rare). |
| `DELETE` | Remove. |

Actions that aren't create/update/delete are `POST` to a verb sub-resource, e.g.
`POST /system/jobs/{id}/cancel`.

## Long-running work

Work that takes more than a moment (scanning a library, ...) runs as a **job**. Starting it returns
`202 Accepted` with the job in the body and its URL in the `Location` header
(`/api/v1/system/jobs/{id}`). Poll that until `state` is `succeeded`, `failed` or `cancelled`.
Starting work that is already queued or running returns the existing job instead of a duplicate.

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
| 401 | `invalid_credentials` | Wrong PIN, pattern or password at sign-in or elevation |
| 403 | `elevation_required` | Admin action without unlocking first; call `POST /auth/sessions/current/elevate` and retry |
| 409 | `conflict` | State conflict (e.g. duplicate name) |
| 422 | `unprocessable` | Request is valid but can't be fulfilled (e.g. file couldn't be probed) |
| 429 | `too_many_attempts` | Too many wrong sign-in attempts for a profile; wait and retry |
| 503 | `busy` | A capacity limit was hit (e.g. too many transcodes); retry later |
| 500 | `internal` | Bug or unexpected failure |

## Media endpoints

Binary and streaming endpoints (`/file`, `/stream`, `/subtitles/...`) return media types rather than
JSON, but use the same problem-details format for errors. Clients don't build these URLs themselves:
they come from the playback plan.

## Authentication

See [design/users.md](design/users.md) for the model. In short:

- A fresh server reports `setup_required: true` from `GET /system/info`; `POST /setup` creates the
  first admin and returns a session.
- Clients show a profile picker from `GET /auth/profiles` (public) and sign in with
  `POST /auth/sessions`, passing the secret the profile's `lock` asks for (`pin`, `pattern`, or none).
  Admins can sign in with `{"kind": "password"}` instead.
- The response contains a session `token`. Send it as `Authorization: Bearer <token>`. Browsers also
  get it as the HTTP-only `svala_session` cookie, so the web UI (and `<video>`/`<track>` URLs) work
  without handling the token.
- Sessions last 90 days and are extended while in use. `DELETE /auth/sessions/current` signs out.
- Admin endpoints (`/users`, `/system/*` except `info`) also need the session to be *elevated*:
  `POST /auth/sessions/current/elevate` with the admin password unlocks them until 15 minutes
  without admin activity, or for 30 days with `remember_unlock: true`.
  Otherwise they answer 403 `elevation_required`, so clients can prompt and retry.
- Everything except `/system/info`, `/openapi.json`, `/setup`, `/auth/profiles` and
  `POST /auth/sessions` requires a session. The OpenAPI spec marks this per operation, and CI checks it.
- Items in libraries a user can't access answer 404, exactly like items that don't exist.
