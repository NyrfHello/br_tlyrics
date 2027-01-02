import { parselrc } from './lrc.mjs';
import { packagelyrics } from './paragraphs.mjs';
import { createtimeoutsignal, lyricsfitduration, parseretryafterms } from './shared.mjs';

const lrclibbase = 'https://lrclib.net/api';
const useragent = 'br#tlyrics/0.1 (local prototype)';
const lrclibcooldownms = 2 * 60 * 1000;

let lrclibblockeduntil = 0;

const ignorehintwords = [
  'vocal',
  'vocals',
  'feat',
  'ft',
  'with',
  'from',
  'version',
  'ver',
  'edit',
  'mix',
  'remix',
  'live',
  'acoustic',
  'instrumental',
  'inst',
  'karaoke',
  'slowed',
  'sped',
  'speed',
  'reverb',
  'nightcore',
  'official',
  'audio',
  'video',
  'lyric',
  'lyrics',
];

const versionmodifiers = [
  'live',
  'acoustic',
  'remix',
  'karaoke',
  'instrumental',
  'slowed',
  'sped',
  'nightcore',
  'reverb',
  'demo',
  'orchestral',
  'piano',
];

function removeparentheses(text) {
  let out = text;
  let prev = '';
  while (out !== prev) {
    prev = out;
    out = out.replace(/\s*[\(\[][^\(\)\[\]]*[\)\]]\s*/g, ' ');
  }
  out = out.replace(/\s+/g, ' ').trim();
  return out || text.trim();
}

function gettokens(text) {
  return String(text || '')
    .toLowerCase()
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    // keep combining marks (\p{M}) so japanese dakuten (が, ば, ぱ) are not stripped
    .replace(/[^\p{L}\p{M}\p{N}\s]+/gu, ' ')
    .normalize('NFC')
    .split(/\s+/)
    .filter(Boolean);
}

// pull useful words out of brackets, e.g. "(vocal: gregor)" -> ["gregor"]
function gethintwords(title) {
  const hints = [];
  for (const match of title.matchAll(/[\(\[]([^\)\]]+)[\)\]]/g)) {
    const parts = match[1].split(/[\s.,/:;!?&-]+/);
    for (let i = 0; i < parts.length; i += 1) {
      const word = parts[i].trim().toLowerCase();
      if (word.length >= 3 && !ignorehintwords.includes(word) && !hints.includes(word)) {
        hints.push(word);
      }
    }
  }
  return hints;
}

function getmodifiers(text) {
  const tokens = gettokens(text);
  const found = [];
  for (let i = 0; i < versionmodifiers.length; i += 1) {
    const mod = versionmodifiers[i];
    if (tokens.includes(mod)) {
      found.push(mod);
    }
  }
  return found;
}

function tokenoverlap(a, b) {
  if (a.length === 0 || b.length === 0) return 0;
  const remaining = b.slice();
  let hits = 0;
  for (let i = 0; i < a.length; i += 1) {
    const idx = remaining.indexOf(a[i]);
    if (idx >= 0) {
      remaining.splice(idx, 1);
      hits += 1;
    }
  }
  return hits / Math.max(a.length, b.length);
}

function containsalltokens(needle, haystack) {
  if (needle.length === 0 || haystack.length === 0) return false;
  const remaining = haystack.slice();
  for (let i = 0; i < needle.length; i += 1) {
    const idx = remaining.indexOf(needle[i]);
    if (idx < 0) return false;
    remaining.splice(idx, 1);
  }
  return true;
}

function hasvalidartistmatch(queryartist, candartist) {
  if (!queryartist || !candartist) return false;
  if (queryartist === candartist) return true;
  const qtokens = gettokens(queryartist);
  const ctokens = gettokens(candartist);
  if (qtokens.length === 0 || ctokens.length === 0) return false;
  return tokenoverlap(qtokens, ctokens) >= 0.6 || (qtokens.length >= 2 && containsalltokens(qtokens, ctokens));
}

function parseduration(raw) {
  if (raw === null || raw === undefined || raw === '') {
    return null;
  }
  const num = Number(raw);
  if (!Number.isFinite(num) || num <= 0) {
    return null;
  }
  return num;
}

async function fetchjson(url, signal) {
  if (Date.now() < lrclibblockeduntil) {
    return { ok: false, ratelimited: true, data: null };
  }
  const merged = createtimeoutsignal(5000, signal);
  try {
    const response = await fetch(url, {
      headers: { 'User-Agent': useragent },
      signal: merged.signal,
    });
    if (response.status === 404) {
      return { ok: true, ratelimited: false, data: null };
    }
    if (response.status === 429 || response.status === 503) {
      const waitms = parseretryafterms(response.headers.get('retry-after'), lrclibcooldownms);
      lrclibblockeduntil = Date.now() + waitms;
      return { ok: false, ratelimited: true, data: null };
    }
    if (!response.ok) {
      throw new Error(`lrclib http ${response.status}`);
    }
    return { ok: true, ratelimited: false, data: await response.json() };
  } finally {
    merged.cleanup();
  }
}

function isreuploadmatch(querytitle, qtokens, ctokens, queryartist, canddur, durationsec, item) {
  if (!queryartist || qtokens.length < 2 || durationsec <= 0 || canddur === null) return false;
  if (Math.abs(canddur - durationsec) > 3) return false;
  const qartisttokens = gettokens(queryartist);
  if (qartisttokens.length === 0) return false;
  if (!containsalltokens(qtokens, ctokens) || !containsalltokens(qartisttokens, ctokens)) return false;
  const querymods = getmodifiers(querytitle);
  const candmods = getmodifiers(`${String(item.trackName || '')} ${String(item.albumName || '')}`);
  for (let i = 0; i < versionmodifiers.length; i += 1) {
    const mod = versionmodifiers[i];
    if (querymods.includes(mod) !== candmods.includes(mod)) return false;
  }
  return true;
}

function isacceptablematch(item, querytitle, queryartist, durationsec) {
  if (!item) return false;
  const wantsinst = getmodifiers(querytitle).includes('instrumental');
  if (item.instrumental && !wantsinst) return false;

  const qclean = (removeparentheses(querytitle) || querytitle).toLowerCase().trim();
  const cclean = (removeparentheses(item.trackName || '') || item.trackName || '').toLowerCase().trim();
  const qtokens = gettokens(qclean);
  const ctokens = gettokens(cclean);
  const canddur = parseduration(item.duration);

  if (durationsec > 0 && canddur !== null && Math.abs(canddur - durationsec) > 35) {
    return false;
  }

  // accept re-upload titles like "<title> by <artist> lyrics" only on exact duration + full title/artist tokens
  if (isreuploadmatch(querytitle, qtokens, ctokens, queryartist, canddur, durationsec, item)) {
    return true;
  }

  if (qtokens.length === 0) {
    if (!cclean || qclean !== cclean) return false;
  } else if (ctokens.length === 0 || tokenoverlap(qtokens, ctokens) < 0.5) {
    return false;
  }

  if (queryartist && item.artistName && !hasvalidartistmatch(queryartist, String(item.artistName).toLowerCase())) {
    const exacttight =
      qtokens.length >= 2 &&
      canddur !== null &&
      durationsec > 0 &&
      Math.abs(canddur - durationsec) <= 3;
    if (!exacttight || tokenoverlap(qtokens, ctokens) < 0.9) return false;
  }

  return true;
}

function rankcandidates(candidates, title, cleantitle, artist, hints, durationsec) {
  if (!Array.isArray(candidates) || candidates.length === 0) return [];

  const artistlower = artist.toLowerCase();
  const titletokens = gettokens(cleantitle);
  const querymods = getmodifiers(title);
  const scored = [];

  for (let i = 0; i < candidates.length; i += 1) {
    const item = candidates[i];
    if (!item || (!item.syncedLyrics && !item.plainLyrics)) continue;
    if (!isacceptablematch(item, title, artistlower, durationsec)) continue;

    let score = item.syncedLyrics ? 35 : 10;

    const candtitle = String(item.trackName || '');
    const candtokens = gettokens(removeparentheses(candtitle) || candtitle);
    score += Math.round(tokenoverlap(titletokens, candtokens) * 50);

    const candartist = String(item.artistName || '').toLowerCase();
    if (artistlower && candartist) {
      if (candartist === artistlower) {
        score += 40;
      } else if (hasvalidartistmatch(artistlower, candartist)) {
        score += 25;
      }
    }

    const candmeta = `${candtitle} ${String(item.albumName || '')}`.toLowerCase();
    for (let h = 0; h < hints.length; h += 1) {
      if (candmeta.includes(hints[h])) {
        score += 15;
      }
    }

    const candmods = getmodifiers(`${candtitle} ${String(item.albumName || '')}`);
    for (let m = 0; m < versionmodifiers.length; m += 1) {
      const mod = versionmodifiers[m];
      if (querymods.includes(mod) !== candmods.includes(mod)) {
        score -= 30;
      }
    }

    const canddur = parseduration(item.duration);
    if (durationsec > 0 && canddur !== null) {
      const diff = Math.abs(canddur - durationsec);
      if (diff <= 2) score += 50;
      else if (diff <= 5) score += 35;
      else if (diff <= 10) score += 20;
      else if (diff <= 20) score += 5;
      else score -= Math.min(25, Math.round(diff - 20));
    } else if (durationsec > 0 && canddur === null) {
      score -= 10;
    }

    scored.push({ item: item, score: score });
  }

  scored.sort((a, b) => b.score - a.score);
  return scored.map((entry) => entry.item);
}

export async function fetchlrcliblyrics(track, durationms, signal) {
  const title = String(track.title || '').trim();
  const artist = String(track.artist || '').trim();
  const album = String(track.album || '').trim();
  if (!title) return null;

  if (Date.now() < lrclibblockeduntil) {
    return { status: 'none', source: null, synced: false, ratelimited: true, paragraphs: [] };
  }

  let durationsec = 0;
  if (durationms > 0) {
    durationsec = Math.round(durationms / 1000);
  }

  const cleantitle = removeparentheses(title) || title;
  const hints = gethintwords(title);
  let plainfallback = null;
  let ratelimited = false;

  if (artist) {
    try {
      const params = new URLSearchParams({ track_name: title, artist_name: artist });
      if (album) params.set('album_name', album);
      // lrclib /api/get only accepts durations between 1 and 3600 seconds
      if (durationsec >= 1 && durationsec <= 3600) {
        params.set('duration', String(durationsec));
      }
      const res = await fetchjson(`${lrclibbase}/get?${params}`, signal);
      if (res.ratelimited) {
        ratelimited = true;
      } else if (res.data && isacceptablematch(res.data, title, artist.toLowerCase(), durationsec)) {
        const result = res.data.syncedLyrics
          ? packagelyrics('lrclib', parselrc(res.data.syncedLyrics), durationms)
          : null;
        const syncinvalid = Boolean(result && result.synced && !lyricsfitduration(result, durationms));
        if (result && result.synced && !syncinvalid) {
          return result;
        }
        // skip plain fallback when the same record has out-of-range synced timestamps (e.g. wrong track version)
        if (!syncinvalid && res.data.plainLyrics) {
          plainfallback = packagelyrics('lrclib', parselrc(res.data.plainLyrics), durationms);
        }
      }
    } catch (err) {
      if (signal && signal.aborted) return null;
      console.warn(`lrclib /get failed for "${title}":`, err.message);
    }
  }

  if (ratelimited) {
    return plainfallback || { status: 'none', source: null, synced: false, ratelimited: true, paragraphs: [] };
  }

  const urls = [];
  if (hints.length > 0) {
    urls.push(`${lrclibbase}/search?${new URLSearchParams({ q: `${cleantitle} ${hints.join(' ')}` })}`);
  }
  if (artist) {
    urls.push(`${lrclibbase}/search?${new URLSearchParams({ track_name: cleantitle, artist_name: artist })}`);
    urls.push(`${lrclibbase}/search?${new URLSearchParams({ q: `${cleantitle} ${artist}` })}`);
  }
  // title-only fallback finds re-uploads (e.g. "<title> by <artist>") hidden past the 20-item artist-filtered cap
  urls.push(`${lrclibbase}/search?${new URLSearchParams({ q: cleantitle })}`);

  for (let i = 0; i < urls.length; i += 1) {
    if (signal && signal.aborted) return null;
    try {
      const res = await fetchjson(urls[i], signal);
      if (res.ratelimited) {
        ratelimited = true;
        break;
      }
      const ranked = rankcandidates(res.data, title, cleantitle, artist, hints, durationsec);
      for (let r = 0; r < ranked.length; r += 1) {
        const match = ranked[r];
        const result = match.syncedLyrics
          ? packagelyrics('lrclib', parselrc(match.syncedLyrics), durationms)
          : null;
        const syncinvalid = Boolean(result && result.synced && !lyricsfitduration(result, durationms));
        if (result && result.synced && !syncinvalid) {
          return result;
        }
        if (!syncinvalid && !plainfallback && match.plainLyrics) {
          plainfallback = packagelyrics('lrclib', parselrc(match.plainLyrics), durationms);
        }
      }
    } catch (err) {
      if (signal && signal.aborted) return null;
      console.warn(`lrclib search failed for "${title}":`, err.message);
    }
  }

  if (plainfallback) return plainfallback;
  if (ratelimited) {
    return { status: 'none', source: null, synced: false, ratelimited: true, paragraphs: [] };
  }
  return null;
}
