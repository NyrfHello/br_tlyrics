import fs from 'node:fs/promises';
import path from 'node:path';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { parselrc } from './lrc.mjs';
import { packagelyrics } from './paragraphs.mjs';
import { fetchlrcliblyrics } from './lrclib.mjs';
import { fetchboidulyrics } from './ttml.mjs';
import { lyricsfitduration, retrycooldownms } from './shared.mjs';

const execfileasync = promisify(execFile);
const sidecarexts = ['.elrc', '.lrc', '.ELRC', '.LRC'];
const maxsidecarbytes = 512 * 1024;
const maxffprobebuffer = 10 * 1024 * 1024;
const maxretries = 4;
const lyrictagregex =
  /^(?:lyrics(?:-[a-z0-9-]+)?|unsynced ?lyrics|synced ?lyrics|©lyr|slt|sylt|uslt|wm\/lyrics(?:_synchronised)?)$/i;

// keep only the currently playing song in memory (no multi-song or disk cache)
let currentkey = null;
let currentdurationms = 0;
let currentlyrics = null;
let loadingkey = null;
let retrycount = 0;
let retryat = 0;
let requestid = 0;
let activecontroller = null;

// 1. check for a .elrc or .lrc file sitting next to the audio file
async function readsidecarlyrics(filepath, durationms, signal) {
  if (!filepath) return null;
  const info = path.parse(filepath);
  const seeninodes = new Set();
  let linesynced = null;
  let plain = null;

  for (let i = 0; i < sidecarexts.length; i += 1) {
    if (signal && signal.aborted) return null;
    const lrcpath = path.join(info.dir, `${info.name}${sidecarexts[i]}`);
    try {
      const stat = await fs.stat(lrcpath);
      if (!stat.isFile()) continue;
      if (stat.ino && seeninodes.has(stat.ino)) continue;
      if (stat.ino) seeninodes.add(stat.ino);
      if (stat.size > maxsidecarbytes) {
        console.warn(`sidecar too large (${stat.size} bytes): ${lrcpath}`);
        continue;
      }
      const text = await fs.readFile(lrcpath, 'utf8');
      const parsed = parselrc(text);
      const packaged = packagelyrics('sidecar', parsed, durationms);
      if (!packaged) continue;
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
      { timeout: 3000, maxBuffer: maxffprobebuffer, signal: signal },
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
  const sidecar = await readsidecarlyrics(track.filepath, durationms, signal);
  if (sidecar && sidecar.wordsynced && lyricsfitduration(sidecar, durationms)) return sidecar;
  if (signal.aborted) return null;

  const embedded = await readembeddedlyrics(track.filepath, durationms, signal);
  if (embedded && embedded.wordsynced && lyricsfitduration(embedded, durationms)) return embedded;
  if (signal.aborted) return null;

  // 3. try cached online ttml (no disk cache); upgrades embedded line-synced tags and coarse/invalid sidecars
  const ttml = await fetchboidulyrics(track, durationms, signal);
  if (signal.aborted) return null;
  if (ttml && ttml.wordsynced) return ttml;

  const ttmlprecise = Boolean(ttml && ttml.synced && !ttml.coarsesynced);
  const sidecarfits = Boolean(sidecar && sidecar.synced && lyricsfitduration(sidecar, durationms));
  const embeddedfits = Boolean(embedded && embedded.synced && lyricsfitduration(embedded, durationms));
  if (sidecarfits && !sidecar.coarsesynced) return sidecar;
  if (ttmlprecise) return ttml;
  if (embeddedfits && !embedded.coarsesynced) return embedded;

  // 4. fall back to lrclib online search (also upgrades coarse/out-of-range local tags when lrclib is precise)
  const online = await fetchlrcliblyrics(track, durationms, signal);
  if (signal.aborted) return null;
  if (online && online.synced && !online.coarsesynced) return online;

  if (sidecarfits) return sidecar;
  if (embeddedfits) return embedded;
  if (ttml && ttml.synced) return ttml;
  if (online && online.synced) return online;

  if (sidecar) return sidecar;
  if (embedded) return embedded;
  if (online) return online;
  return { status: 'none', source: null, synced: false, paragraphs: [] };
}

function maketrackkey(track) {
  return `${track.id}::${track.title}::${track.artist}::${track.album}::${track.filepath || ''}`;
}

export function getlyricsfortrack(track, durationms, isplaying) {
  if (!track || (!track.title && !track.filepath)) {
    return { status: 'none', source: null, synced: false, paragraphs: [] };
  }

  const key = maketrackkey(track);
  const dur = Number(durationms) || 0;
  const activeplay = isplaying !== false;

  // re-resolve if duration arrived late after a durationless lookup completed
  const durationarrived =
    currentkey === key &&
    currentlyrics &&
    currentdurationms === 0 &&
    dur > 0 &&
    loadingkey !== key &&
    (currentlyrics.status === 'none' || currentlyrics.source === 'lrclib' || currentlyrics.source === 'ttml' || !currentlyrics.synced);
  const shouldretry =
    activeplay &&
    currentkey === key &&
    currentlyrics &&
    currentlyrics.status === 'none' &&
    retrycount < maxretries &&
    Date.now() >= retryat;

  if (currentkey === key && currentlyrics && !durationarrived && !shouldretry) {
    return currentlyrics;
  }

  if (currentkey !== key || durationarrived || shouldretry) {
    if (activecontroller) {
      activecontroller.abort();
      activecontroller = null;
    }
    if (currentkey !== key) {
      retrycount = 0;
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
          const delay = retrycooldownms * Math.pow(2, retrycount);
          retrycount += 1;
          retryat = Date.now() + delay;
        } else {
          retrycount = 0;
          retryat = 0;
        }
      })
      .catch((err) => {
        if (myid !== requestid || currentkey !== key) return;
        console.warn('lyrics lookup failed:', err.message);
        currentlyrics = { status: 'none', source: null, synced: false, paragraphs: [] };
        const delay = retrycooldownms * Math.pow(2, retrycount);
        retrycount += 1;
        retryat = Date.now() + delay;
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
