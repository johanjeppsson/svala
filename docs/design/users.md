# Users, profiles and access

Svala is a household media server on a LAN. Sign-in should feel like picking a profile on a TV, not
logging into a website, while still keeping kids out of grown-up libraries and admin settings.

## Profiles and locks

Every user is a profile in the picker (`GET /auth/profiles`). Each profile has a **lock**:

| Lock | Sign-in | Typical use |
|---|---|---|
| `none` | Pick the profile | Kids, shared "Family" profile |
| `pin` | 4–8 digits | Grown-ups on phones and the web |
| `pattern` | 4–8 D-pad presses (`up`/`down`/`left`/`right`) | Grown-ups on the TV: no on-screen keyboard needed |

Locks keep honest people out of the wrong profile. They are short by design, so the server adds
brute-force protection: after 5 wrong attempts a profile is locked for a minute (429
`too_many_attempts`). Secrets are stored as Argon2 hashes; changing a lock signs the profile out on
its other devices.

## Roles and elevation

- **member**: watches what their library access allows, and can change their own lock.
- **admin**: also manages users, libraries and settings. Admins have a **password** (8+
  characters) in addition to their profile lock.

An admin's everyday session (signed in from the picker) is not trusted for admin actions. Those need
the session to be **elevated** by entering the password, which lasts 15 minutes. Signing in with the
password directly gives an elevated session. This means a kid who finds a parent's TV session still
can't change settings or users.

Invariants: there is always at least one admin (deleting or demoting the last one is a 409), and
admins always have a password (setting role `admin` requires one).

## Library access

Kids' profiles are restricted by **library**: each user has either access to all libraries
(including ones added later) or an explicit list. Each scanned folder becomes a library
(`GET /libraries`). Items outside a user's libraries are invisible: lists omit them and direct
requests answer 404, so their existence isn't leaked.

Age-rating based filtering needs metadata from identification and is planned for that milestone.

## Sessions

`POST /auth/sessions` returns a random 256-bit token (stored server-side only as a SHA-256 hash). It
works as a bearer token for apps and as an HTTP-only, `SameSite=Lax` cookie for browsers. Sessions
last 90 days from last use. The server is LAN-only for now; remote access will need TLS and a
review of these defaults first.

## First run

A server with no users reports `setup_required: true`. `POST /setup` creates the first admin and
is refused once any user exists.

## Not yet

- Watch state (progress, played, continue watching, next up): the next PR.
- Session management UI (list and revoke devices).
- Age ratings and per-library parental settings.
