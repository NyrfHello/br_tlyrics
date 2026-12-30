import fs from 'node:fs/promises';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { parselrc } from './lrc.mjs';
import { packagelyrics } from './paragraphs.mjs';
import { fetchlrcliblyrics } from './lrclib.mjs';

const execfileasync = promisify(execFile);
const sidecarexts = ['.elrc', '.lrc', '.ELRC', '.LRC'];
const lyrictagregex =
  /^(?:lyrics(?:-[a-z0-9-]+)?|unsynced ?lyrics|synced ?lyrics|©lyr|slt|sylt|uslt|wm\/lyrics(?:_synchronised)?)$/i;
const retrycooldownms = 15000;

// keep only the currently playing song in memory (no multi-song or disk cache)
let currentkey = null;
let currentdurationms = 0;
let currentlyrics = null;
let loadingkey = null;
let retryat = 0;
let requestid = 0;
let activecontroller = null;

function istrustedsynced(parsed) {
  if (!parsed || !parsed.synced) return false;
  return parsed.lines.length >= 2;
}

// 1. check for a .elrc or .lrc file sitting next to the audio file
async function readsidecarlyrics(filepath, durationms) {
  if (!filepath) return null;
  const info = path.parse(filepath);
  let linesynced = null;
  let plain = null;

  for (let i = 0; i < sidecarexts.length; i += 1) {
    const lrcpath = path.join(info.dir, `${info.name}${sidecarexts[i]}`);
    try {
      const stat = await fs.stat(lrcpath);
      if (!stat.isFile()) continue;
      const text = await fs.readFile(lrcpath, 'utf8');
      const parsed = parselrc(text);
      const packaged = packagelyrics('sidecar', parsed, durationms);
      if (!packaged) continue;
      if (packaged.synced && !istrustedsynced(parsed)) {
        packaged.synced = false;
        packaged.wordsynced = false;
      }
      if (packaged.wordsynced) return packaged;
      if (packaged.synced && !linesynced) linesynced = packaged;
      else if (!plain) plain = packaged;
    } catch (err) {
      if (err && err.code !== 'ENOENT') {
        console.warn(`sidecar read failed for ${lrcpath}:`, err.message);
      }
    }
  }

  return linesynced || plain;
}

// 2. check for lyrics embedded inside format and stream tags using ffprobe
async function readembeddedlyrics(filepath, durationms, signal) {
  if (!filepath) return null;
  try {
    const stat = await fs.stat(filepath);
    if (!stat.isFile()) return null;

    const result = await execfileasync(
      'ffprobe',
      ['-v', 'quiet', '-print_format', 'json', '-show_entries', 'format_tags:stream_tags', '-i', filepath],
      { timeout: 3000, maxBuffer: 2 * 1024 * 1024, signal: signal },
    );
    const data = JSON.parse(result.stdout);
    const tagsets = [];
    if (data && data.format && data.format.tags) {
      tagsets.push(data.format.tags);
    }
    if (data && Array.isArray(data.streams)) {
      for (let i = 0; i < data.streams.length; i += 1) {
        if (data.streams[i] && data.streams[i].tags) {
          tagsets.push(data.streams[i].tags);
        }
      }
    }

    let linesyncedfallback = null;
    let plainfallback = null;
    for (let t = 0; t < tagsets.length; t += 1) {
      const tags = tagsets[t];
      const keys = Object.keys(tags);
      for (let i = 0; i < keys.length; i += 1) {
        const key = keys[i];
        const value = tags[key];
        if (typeof value !== 'string' || !value.trim()) continue;
        if (!lyrictagregex.test(key.trim())) continue;

        const parsed = parselrc(value);
        const packaged = packagelyrics('embedded', parsed, durationms);
        if (!packaged) continue;
        if (packaged.synced && !istrustedsynced(parsed)) {
          packaged.synced = false;
          packaged.wordsynced = false;
        }

        // prefer true word-synced elrc tags over line-level tags
        if (packaged.wordsynced) {
          return packaged;
        }
        if (packaged.synced && !linesyncedfallback) {
          linesyncedfallback = packaged;
        } else if (!plainfallback) {
          plainfallback = packaged;
        }
      }
    }
    return linesyncedfallback || plainfallback;
  } catch (err) {
    if (signal && signal.aborted) return null;
    if (err && err.code !== 'ENOENT' && err.code !== 'ABORT_ERR') {
      console.warn(`ffprobe failed for ${filepath}:`, err.message);
    }
    return null;
  }
}

async function resolvelyrics(track, durationms, signal) {
  const sidecar = await readsidecarlyrics(track.filepath, durationms);
  if (sidecar && sidecar.wordsynced) return sidecar;
  if (signal.aborted) return null;

  const embedded = await readembeddedlyrics(track.filepath, durationms, signal);
  if (embedded && embedded.wordsynced) return embedded;
  if (signal.aborted) return null;

  if (sidecar && sidecar.synced) return sidecar;
  if (embedded && embedded.synced) return embedded;

  // 3. fall back to lrclib online search
  const online = await fetchlrcliblyrics(track, durationms, signal);
  if (signal.aborted) return null;
  if (online && online.synced) return online;

  if (sidecar) return sidecar;
  if (embedded) return embedded;
  if (online) return online;
  return { status: 'none', source: null, synced: false, paragraphs: [] };
}

function maketrackkey(track) {
  return `${track.id}::${track.title}::${track.artist}::${track.album}::${track.filepath || ''}`;
}

export function getlyricsfortrack(track, durationms) {
  if (!track || (!track.title && !track.filepath)) {
    return { status: 'none', source: null, synced: false, paragraphs: [] };
  }

  const key = maketrackkey(track);
  const dur = Number(durationms) || 0;

  // re-resolve if duration arrived late on a previously durationless lookup, or retry transient 'none'
  const durationarrived =
    currentkey === key &&
    currentlyrics &&
    currentdurationms === 0 &&
    dur > 0 &&
    (currentlyrics.status === 'none' || currentlyrics.source === 'lrclib' || !currentlyrics.synced);
  const shouldretry =
    currentkey === key &&
    currentlyrics &&
    currentlyrics.status === 'none' &&
    Date.now() >= retryat;

  if (currentkey === key && currentlyrics && !durationarrived && !shouldretry) {
    return currentlyrics;
  }

  if (currentkey !== key || durationarrived || shouldretry) {
    if (activecontroller) {
      activecontroller.abort();
      activecontroller = null;
    }
    currentkey = key;
    currentdurationms = dur;
    currentlyrics = null;
    loadingkey = null;
    retryat = 0;
  }

  if (loadingkey !== key) {
    loadingkey = key;
    const controller = new AbortController();
    activecontroller = controller;
    const myid = (requestid += 1);
    resolvelyrics(track, dur, controller.signal)
      .then((result) => {
        if (myid !== requestid || currentkey !== key || !result) return;
        currentlyrics = result;
        if (result.status === 'none') {
          retryat = Date.now() + retrycooldownms;
        }
      })
      .finally(() => {
        if (myid === requestid) {
          loadingkey = null;
          activecontroller = null;
        }
      });
  }

  return { status: 'loading', source: null, synced: false, paragraphs: [] };
}
