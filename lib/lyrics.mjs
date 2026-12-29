import fs from 'node:fs/promises';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { parseLrc } from './lrc.mjs';
import { packageLyrics } from './paragraphs.mjs';
import { fetchLrclibLyrics } from './lrclib.mjs';

const execFileAsync = promisify(execFile);
const MAX_CACHE_ITEMS = 200;

const lyricsCache = {};
const loadingTracks = {};

// 1. Check for a .lrc file sitting next to the audio file
async function readSidecarLyrics(filePath) {
  if (!filePath) return null;
  const info = path.parse(filePath);
  const lrcPath = path.join(info.dir, `${info.name}.lrc`);

  try {
    const stat = await fs.stat(lrcPath);
    if (!stat.isFile()) return null;
    const text = await fs.readFile(lrcPath, 'utf8');
    return packageLyrics('sidecar', parseLrc(text));
  } catch {
    return null;
  }
}

// 2. Check for lyrics embedded inside the audio file tags using ffprobe
async function readEmbeddedLyrics(filePath) {
  if (!filePath) return null;
  try {
    const stat = await fs.stat(filePath);
    if (!stat.isFile()) return null;

    const result = await execFileAsync(
      'ffprobe',
      ['-v', 'quiet', '-print_format', 'json', '-show_entries', 'format_tags', '-i', filePath],
      { timeout: 3000, maxBuffer: 2 * 1024 * 1024 },
    );
    const data = JSON.parse(result.stdout);
    const tags = data && data.format && data.format.tags;
    if (!tags || typeof tags !== 'object') return null;

    let lineSyncedFallback = null;
    let plainFallback = null;
    const keys = Object.keys(tags);
    for (let i = 0; i < keys.length; i += 1) {
      const key = keys[i];
      const value = tags[key];
      if (typeof value !== 'string' || !value.trim()) continue;

      const lowerKey = key.toLowerCase();
      if (!lowerKey.includes('lyric') && lowerKey !== '©lyr') continue;

      const parsed = parseLrc(value);
      const packaged = packageLyrics('embedded', parsed);
      if (!packaged) continue;

      // Prefer true word-synced ELRC tags over line-level tags
      if (packaged.wordSynced) {
        return packaged;
      }
      if (packaged.synced && !lineSyncedFallback) {
        lineSyncedFallback = packaged;
      } else if (!plainFallback) {
        plainFallback = packaged;
      }
    }
    return lineSyncedFallback || plainFallback;
  } catch {
    return null;
  }
}

function saveToCache(key, result) {
  const keys = Object.keys(lyricsCache);
  if (keys.length >= MAX_CACHE_ITEMS) {
    delete lyricsCache[keys[0]];
  }
  lyricsCache[key] = result;
}

async function resolveLyrics(track, durationMs) {
  const sidecar = await readSidecarLyrics(track.filePath);
  if (sidecar && sidecar.synced) return sidecar;

  const embedded = await readEmbeddedLyrics(track.filePath);
  if (embedded && embedded.synced) return embedded;

  // 3. Fall back to LRCLIB online search
  const online = await fetchLrclibLyrics(track, durationMs);
  if (online && online.synced) return online;

  if (sidecar) return sidecar;
  if (embedded) return embedded;
  if (online) return online;
  return { status: 'none', source: null, synced: false, paragraphs: [] };
}

export function getLyricsForTrack(track, durationMs) {
  const key = track.id;
  if (Object.hasOwn(lyricsCache, key)) {
    return lyricsCache[key];
  }

  if (!Object.hasOwn(loadingTracks, key)) {
    loadingTracks[key] = true;
    resolveLyrics(track, durationMs)
      .then((result) => {
        saveToCache(key, result);
      })
      .finally(() => {
        delete loadingTracks[key];
      });
  }

  return { status: 'loading', source: null, synced: false, paragraphs: [] };
}
