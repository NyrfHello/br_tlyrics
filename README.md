# br#tlyrics

A localhost *brat*-styled synced music lyrics display driven by your local media player (zero npm dependencies).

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
1. Sidecar `.lrc` file next to the local audio file
2. Embedded lyrics tag read via `ffprobe` (prefers word-synced ELRC `<mm:ss.xxx>`)
3. [LRCLIB](https://lrclib.net) online fallback

Apple Music / ELRC vocalist prefixes (`v1:`, `v2:`, `bg:`) are stripped and syllable-split word tags (`ba<ts>by`) are merged back into whole words. Tracks with only line-level timestamps use syllable-based word pacing.

## Keybinds
| Key | Action |
| --- | --- |
| `z` | Cycle background (`white → red → orange → yellow → green → blue → indigo → purple → black → white`) |
| `Backspace` | Toggle auto `white ↔ black` swap on each new lyric paragraph |
| `s` | Toggle `brat` (flat blurred text) / `outline` |
| `t` | Cycle idle/title display (`title` → `...` → `♫`) |
| `[` / `]` / `\` | Adjust per-track sync offset (`-100ms` / `+100ms` / reset, saved in `localStorage`) |
| `f` | Toggle fullscreen |
| `d` | Toggle demo mode |
| `h` | Hide/show HUD and cursor |
| `Space` / `←` / `→` / `r` | Play/pause, prev/next paragraph, replay (demo mode only) |

## Font notice
`Arial Narrow` is used first if installed on your system. Otherwise the app serves the bundled **Liberation Sans Narrow** (`v1.07.5`, metric-compatible open-source clone of Arial Narrow) under GPLv2 with Font Exception — see `public/fonts/License.txt` and `public/fonts/COPYING`.
