# br#tlyrics

A localhost *brat*-styled synced music lyrics display driven by your local media player (zero npm dependencies, no server disk cache).

## Requirements
- Node.js 18+ (tested on Node 22)
- `playerctl` (MPRIS-compatible player such as Audacious, Spotify, mpv, VLC, or a browser tab)
- `ffprobe` (optional, for reading embedded lyrics tags from local audio files)

## Run
```bash
node server.mjs
```
Then open **http://127.0.0.1:3000** or **http://localhost:3000** (override port with `PORT=8080 node server.mjs`).

## Tests
```bash
node --test
```

## How lyrics are resolved
Sync quality takes priority over source order:
1. Word-synced ELRC sidecar (`.elrc` / `.lrc`) or embedded tag (`format_tags` + `stream_tags` via `ffprobe`) that fits track duration
2. Online word-synced TTML (via `lyrics-api.boidu.dev`, cached entries only; no API key, no disk cache)
3. Millisecond-accurate line-synced sidecar
4. Online millisecond-accurate line-synced TTML (upgrades embedded line-synced tags and coarse whole-second local tags)
5. Millisecond-accurate embedded line-synced tag
6. Line-synced [LRCLIB](https://lrclib.net) online fallback (also upgrades coarse/out-of-range local tags when precise)
7. Plain unsynced sidecar, embedded, or LRCLIB lyrics

Single-line stamped tags are downgraded to plain lyrics consistently across all sources. Apple Music / ELRC vocalist prefixes (`v1:`, `v2:`, `bg:`) are stripped, Latin syllable-split tags (`ba<ts>by`) are merged back into whole words, spaceless CJK/Hangul inline tags stay separate, and empty break timestamps close the preceding line. Only the currently playing song is kept in memory on the server (browser `localStorage` stores per-track sync offsets up to `±30s`).

## Language modes (`l`)
- **normal:** original lyrics
- **romaji:** instant offline romanization for Korean Hangul (including Compatibility Jamo), Japanese kana (including halfwidth), and Cyrillic; Japanese kanji and Chinese hanzi use Google Translate (`dt=rm`) with automatic `kanjiapi.dev` fallback for Japanese kanji when Google is rate-limited
- **translation:** batched translation to any target language (default English, selectable via `g`; includes Latin-script languages, skips obvious English lines only when targeting `en`, and skips lines already matching the target script/language) via Google Translate with automatic MyMemory fallback and provider cooldowns on `429`/`403`/`503`

## Keybinds
| Key | Action |
| --- | --- |
| `z` / `Shift+Z` | Next / previous background (`white → red → orange → yellow → green → blue → indigo → purple → pink → cyan → black → gray → white`; white text on `black` only) |
| `Backspace` | Toggle auto `white ↔ black` swap on each new lyric paragraph |
| `s` | Toggle `brat` (flat blurred text) / `outline` |
| `t` | Cycle idle/title display (`title` → `...` → `♫`) |
| `l` | Cycle language mode (`normal` → `romaji` → `translation`, live mode only) |
| `g` | Open searchable translation target language picker (saved in `localStorage`) |
| `[` / `]` / `\` | Adjust per-track sync offset (`-100ms` / `+100ms` / reset, live mode only, clamped to `±30s`) |
| `Shift+[` / `Shift+]` | Fine per-track sync offset (`-25ms` / `+25ms`) |
| `Space` | Play / pause (live player or demo) |
| `←` / `→` | Seek `-5s` / `+5s` (live) or prev / next paragraph (demo) |
| `n` / `p` | Next / previous track (live player) |
| `r` | Replay current paragraph (demo mode only) |
| `f` | Toggle fullscreen (auto-hides HUD and cursor; restores prior state and manual `h` state on exit) |
| `d` | Toggle demo mode |
| `h` | Manually hide/show HUD and cursor (otherwise auto-hides after 3s idle) |

## Font notice
`Arial Narrow` is used first if installed on your system. Otherwise the app serves the bundled **Liberation Sans Narrow** (`v1.07.5`, metric-compatible open-source clone of Arial Narrow) under GPLv2 with Font Exception — see `public/fonts/License.txt` and `public/fonts/COPYING`.
