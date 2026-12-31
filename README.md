# br#tlyrics

A localhost *brat*-styled synced music lyrics display driven by your local media player (zero npm dependencies, no disk cache).

## Requirements
- Node.js 18+ (tested on Node 22)
- `playerctl` (MPRIS-compatible player such as Audacious, Spotify, mpv, VLC, or a browser tab)
- `ffprobe` (optional, for reading embedded lyrics tags from local audio files)

## Run
```bash
node server.mjs
```
Then open **http://127.0.0.1:3000** (override port with `PORT=8080 node server.mjs`).

## How lyrics are resolved
1. Sidecar `.elrc` / `.lrc` file next to the local audio file
2. Embedded lyrics tags (`format_tags` + `stream_tags`) read via `ffprobe` (prefers word-synced ELRC `<mm:ss.xxx>`)
3. [LRCLIB](https://lrclib.net) online fallback

Apple Music / ELRC vocalist prefixes (`v1:`, `v2:`, `bg:`) are stripped, Latin syllable-split tags (`ba<ts>by`) are merged back into whole words, and spaceless CJK/Hangul inline tags stay separate. Only the currently playing song (and active mode) is kept in memory — nothing is cached to disk.

## Language modes (`l`)
- **normal:** original lyrics
- **romaji:** instant offline romanization for Korean Hangul, Japanese kana, and Cyrillic; Japanese kanji and Chinese hanzi use Google Translate (`dt=rm`) with automatic `kanjiapi.dev` fallback for Japanese kanji when Google is rate-limited
- **translation:** batched English translation via Google Translate with automatic MyMemory fallback (and a 10-minute Google cooldown on HTTP `429`)

## Keybinds
| Key | Action |
| --- | --- |
| `z` / `Shift+Z` | Next / previous background (`white → red → orange → yellow → green → blue → indigo → purple → pink → cyan → black → gray → white`; white text on `black` only) |
| `Backspace` | Toggle auto `white ↔ black` swap on each new lyric paragraph |
| `s` | Toggle `brat` (flat blurred text) / `outline` |
| `t` | Cycle idle/title display (`title` → `...` → `♫`) |
| `l` | Cycle language mode (`normal` → `romaji` → `translation`) |
| `[` / `]` / `\` | Adjust per-track sync offset (`-100ms` / `+100ms` / reset, clamped to `±30s`, saved in `localStorage`) |
| `Shift+[` / `Shift+]` | Fine per-track sync offset (`-25ms` / `+25ms`) |
| `Space` | Play / pause (live player or demo) |
| `←` / `→` | Seek `-5s` / `+5s` (live) or prev / next paragraph (demo) |
| `n` / `p` | Next / previous track (live player) |
| `r` | Replay current paragraph (demo mode only) |
| `f` | Toggle fullscreen (auto-hides HUD and cursor; restores prior state on exit) |
| `d` | Toggle demo mode |
| `h` | Manually hide/show HUD and cursor (otherwise auto-hides after 3s idle) |

## Font notice
`Arial Narrow` is used first if installed on your system. Otherwise the app serves the bundled **Liberation Sans Narrow** (`v1.07.5`, metric-compatible open-source clone of Arial Narrow) under GPLv2 with Font Exception — see `public/fonts/License.txt` and `public/fonts/COPYING`.
