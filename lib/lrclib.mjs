import { parseLrc } from './lrc.mjs';
import { packageLyrics } from './paragraphs.mjs';

const LRCLIB_BASE = 'https://lrclib.net/api';
const USER_AGENT = 'br#tlyrics/0.1 (local prototype)';

const IGNORE_HINT_WORDS = [
  'vocal',
  'vocals',
  'feat',
  'ft',
  'featuring',
  'ver',
  'version',
  'mix',
  'edit',
  'radio',
  'official',
  'audio',
  'video',
  'remaster',
  'remastered',
  'instrumental',
  'nightcore',
  'slowed',
  'reverb',
];

function removeParentheses(text) {
  return text.replace(/\s*[\(\[][^\)\]]*[\)\]]\s*/g, ' ').replace(/\s+/g, ' ').trim();
}

// Pull useful words out of brackets, e.g. "(Vocal. Yisang)" -> ["yisang"]
function getHintWords(title) {
  const hints = [];
  for (const match of title.matchAll(/[\(\[]([^\)\]]+)[\)\]]/g)) {
    const parts = match[1].split(/[\s.,/&-]+/);
    for (let i = 0; i < parts.length; i += 1) {
      const word = parts[i].trim().toLowerCase();
      if (word.length >= 3 && !IGNORE_HINT_WORDS.includes(word)) {
        hints.push(word);
      }
    }
  }
  return hints;
}

async function fetchJson(url) {
  const response = await fetch(url, {
    headers: { 'User-Agent': USER_AGENT },
    signal: AbortSignal.timeout(5000),
  });
  if (response.status === 404) return null;
  if (!response.ok) {
    throw new Error(`HTTP ${response.status}`);
  }
  return response.json();
}

function pickBestMatch(candidates, artist, durationSec) {
  if (!Array.isArray(candidates) || candidates.length === 0) return null;

  const artistLower = artist.toLowerCase();
  let best = null;
  let bestScore = -9999;

  for (let i = 0; i < candidates.length; i += 1) {
    const item = candidates[i];
    if (!item || (!item.syncedLyrics && !item.plainLyrics)) continue;

    let score = 10;
    if (item.syncedLyrics) {
      score = 100;
    }

    const candArtist = String(item.artistName || '').toLowerCase();
    if (artistLower && candArtist) {
      if (
        candArtist === artistLower ||
        candArtist.includes(artistLower) ||
        artistLower.includes(candArtist)
      ) {
        score += 40;
      }
    }

    if (durationSec > 0 && Number.isFinite(Number(item.duration))) {
      const diff = Math.abs(Number(item.duration) - durationSec);
      if (diff > 15) continue;
      if (diff <= 3) score += 50;
      else if (diff <= 8) score += 25;
      else score += 15 - diff;
    }

    if (score > bestScore) {
      bestScore = score;
      best = item;
    }
  }

  return best;
}

export async function fetchLrclibLyrics(track, durationMs) {
  const title = track.title.trim();
  const artist = track.artist.trim();
  const album = track.album.trim();
  if (!title) return null;

  let durationSec = 0;
  if (durationMs > 0) {
    durationSec = Math.round(durationMs / 1000);
  }

  try {
    if (artist) {
      const params = new URLSearchParams({ track_name: title, artist_name: artist });
      if (album) params.set('album_name', album);
      if (durationSec > 0) params.set('duration', String(durationSec));
      const exact = await fetchJson(`${LRCLIB_BASE}/get?${params}`);
      if (exact && exact.syncedLyrics) {
        const result = packageLyrics('lrclib', parseLrc(exact.syncedLyrics));
        if (result) return result;
      }
    }

    const cleanTitle = removeParentheses(title) || title;
    const hints = getHintWords(title);
    const urls = [];

    if (hints.length > 0) {
      urls.push(`${LRCLIB_BASE}/search?${new URLSearchParams({ q: `${cleanTitle} ${hints.join(' ')}` })}`);
    }
    if (artist) {
      urls.push(`${LRCLIB_BASE}/search?${new URLSearchParams({ track_name: cleanTitle, artist_name: artist })}`);
      urls.push(`${LRCLIB_BASE}/search?${new URLSearchParams({ q: `${cleanTitle} ${artist}` })}`);
    } else {
      urls.push(`${LRCLIB_BASE}/search?${new URLSearchParams({ q: cleanTitle })}`);
    }

    let plainFallback = null;
    for (let i = 0; i < urls.length; i += 1) {
      const list = await fetchJson(urls[i]);
      const match = pickBestMatch(list, artist, durationSec);
      if (!match) continue;
      if (match.syncedLyrics) {
        const result = packageLyrics('lrclib', parseLrc(match.syncedLyrics));
        if (result) return result;
      }
      if (!plainFallback && match.plainLyrics) {
        plainFallback = packageLyrics('lrclib', parseLrc(match.plainLyrics));
      }
    }
    return plainFallback;
  } catch (err) {
    console.warn(`LRCLIB lookup failed for "${title}":`, err.message);
    return null;
  }
}
