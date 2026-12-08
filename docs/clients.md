# Clients

Svala has several clients, and they should feel like one product. Three rules keep them from
drifting apart:

1. **The server decides, clients display.** What to show (rows, the next episode, resume points,
   how to play a file) comes from the API. A client shouldn't work out on its own what another
   client works out differently.
2. **One look.** Colors and sizes live in [`design/tokens.json`](../design/tokens.json);
   `node design/gen.mjs` writes each client's copy and CI fails if a copy is stale. Text sizes and
   spacing may scale per platform (a TV is read from across the room), but the palette, shapes
   and proportions are shared.
3. **This table is kept honest.** A change that adds or alters something users see either does
   it in every client, or marks the gap here in the same PR.

Speed is a feature: every screen shows cached content at once and refreshes in the background,
and speed is judged on optimized release builds only.

Legend: ✅ done · 🟡 partly (see note) · ❌ missing · — not applicable

| Feature | Web | Android TV | Phone | Notes |
|---|---|---|---|---|
| **Getting in** | | | | |
| First-run setup (admin account, first library) | ✅ | — | — | the apps point to the web app if the server isn't set up |
| Connect to a server by address | — | ✅ | ✅ | |
| Profile picker | ✅ | ✅ | ✅ | |
| PIN / pattern unlock | ✅ | ✅ | ✅ | TV: number pad or the remote's digits; pattern with the arrow keys; phone: number pad, pattern with arrow buttons |
| Password sign-in | ✅ | ✅ | ✅ | TV: "Use password instead" on the PIN screen; on a pattern screen, OK before any arrows |
| Switch profile / sign out | ✅ | ✅ | ✅ | |
| **Browsing** | | | | |
| Home rows (Continue watching, Next up, a row per library) | ✅ | ✅ | ✅ | from `GET /me/home`: the server picks and orders the rows |
| A page per library (posters) | ✅ | ✅ | ✅ | TV: as tabs on Home; phone: tabs too |
| Search within a library | ✅ | ✅ | ✅ | web: the filter box in the top bar, and genre chips; phone: the same, at the top of each library; TV: a Search chip opens the keyboard (or voice) and the grid narrows as you type. Phone and TV share the filtering in `LibraryContent` |
| Series page with seasons | ✅ | ✅ | ✅ | |
| Genres, rating and age rating (TMDB) | ✅ | 🟡 | 🟡 | web: series page, player and genre chips on library pages; TV and phone: series page and genre chips (films have no page of their own on TV and phone) |
| Age limit per profile | ✅ | ✅ | ✅ | set by an admin on the web (Admin → Profiles); the server filters every list, so clients need nothing |
| Mark watched / unwatched | ✅ | ✅ | ✅ | TV: long-press an episode or a Home card; "Mark all watched" on the series page; phone: long-press, the same |
| Remove from Continue watching / Next up | ✅ | ✅ | ✅ | server rows say `can_hide`; web: ✕ on the card (with Undo), TV: long-press OK, phone: long-press. Comes back when played again |
| Opens on what it showed last time | ❌ | ✅ | ✅ | the apps keep Home on disk and refresh it in the background; the web starts clean on reload |
| Going back keeps your place | ✅ | ✅ | ✅ | all show the last copy at once (same scroll position) and refresh it in the background |
| **Playing** | | | | |
| Resume or start over | ✅ | ✅ | ✅ | |
| Progress reporting | ✅ | ✅ | ✅ | |
| Seeking in converted streams (restart) | ✅ | ✅ | ✅ | |
| Audio track choice | ✅ | ✅ | ✅ | |
| Subtitles | ✅ | ✅ | ✅ | all say when embedded subtitles are being extracted the first time |
| Up next: the next episode at the end | ✅ | ✅ | ✅ | `getItem` returns `next_episode`; a card offers it and plays it after 10 s unless the profile's `autoplay_next` is off (Admin → Profiles), then it only offers. TV: "Play now" has focus, so OK plays it |
| A film split over files (cd1, cd2) plays as one | ✅ | ✅ | ✅ | the server lists the first part; `next_part_id` says what comes next |
| Choose between versions of a title | ✅ | ✅ | ✅ | the server lists each title once, as its best version; `getItem` returns `versions`. Web: Version in the player; TV: ▼ in the player; phone: "Version, audio & subtitles". Switching starts the other copy from its own resume point |
| Shows how it's played (direct / converted) | ✅ | ✅ | ✅ | |
| Episodes without a real title show no name (not the series name twice) | ✅ | ✅ | ✅ | |
| **Your account** | | | | |
| Signed-in devices | ✅ | 🟡 | 🟡 | TV and phone: list and sign out others; renaming stays in the web app |
| **Admin** (libraries, jobs, users, identification, settings, dashboard) | ✅ | — | — | admin stays in the web app |
