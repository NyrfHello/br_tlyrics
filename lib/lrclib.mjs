import { parselrc } from './lrc.mjs';
import { packagelyrics } from './paragraphs.mjs';

const lrclibbase = 'https://lrclib.net/api';
const useragent = 'br#tlyrics/0.1 (local prototype)';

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
    .replace(/[^\p{L}\p{N}\s]+/gu, ' ')
    .split(/\s+/)
    .filter(Boolean);
}

// pull useful words out of brackets, e.g. "(vocal. gregor)" -> ["gregor"]
function gethintwords(title) {
  const hints = [];
  for (const match of title.matchAll(/[\(\[]([^\)\]]+)[\)\]]/g)) {
    const parts = match[1].split(/[\s.,/&-]+/);
    for (let i = 0; i < parts.length; i += 1) {
      const word = parts[i].trim().toLowerCase();
      if (word.length >= 3 && !ignorehintwords.includes(word)) {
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
  let hits = 0;
  for (let i = 0; i < a.length; i += 1) {
    if (b.includes(a[i])) hits += 1;
  }
  return hits / Math.max(a.length, b.length);
}

function hasvalidartistmatch(queryartist, candartist) {
  if (!queryartist || !candartist) return false;
  if (queryartist === candartist) return true;
  const qtokens = gettokens(queryartist);
  const ctokens = gettokens(candartist);
  if (qtokens.length === 0 || ctokens.length === 0) return false;
  return tokenoverlap(qtokens, ctokens) >= 0.6;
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

function mergesig(signal) {
  const timeout = AbortSignal.timeout(5000);
  if (!signal) return timeout;
  return AbortSignal.any([signal, timeout]);
}

async function fetchjson(url, signal) {
  const response = await fetch(url, {
    headers: { 'User-Agent': useragent },
    signal: mergesig(signal),
  });
  if (response.status === 404) return null;
  if (!response.ok) {
    throw new Error(`lrclib http ${response.status}`);
  }
  return response.json();
}

function isacceptablematch(item, querytitle, queryartist, durationsec) {
  if (!item) return false;
  const wantsinst = getmodifiers(querytitle).includes('instrumental');
  if (item.instrumental && !wantsinst) return false;

  const qtokens = gettokens(removeparentheses(querytitle) || querytitle);
  const ctokens = gettokens(removeparentheses(item.trackName || '') || item.trackName || '');
  if (qtokens.length > 0 && ctokens.length > 0 && tokenoverlap(qtokens, ctokens) < 0.5) {
    return false;
  }

  const canddur = parseduration(item.duration);
  if (durationsec > 0 && canddur !== null && Math.abs(canddur - durationsec) > 35) {
    return false;
  }

  if (queryartist && item.artistName && !hasvalidartistmatch(queryartist, String(item.artistName).toLowerCase())) {
    if (tokenoverlap(qtokens, ctokens) < 0.9) return false;
  }

  return true;
}

function pickbestmatch(candidates, title, cleantitle, artist, hints, durationsec) {
  if (!Array.isArray(candidates) || candidates.length === 0) return null;

  const artistlower = artist.toLowerCase();
  const titletokens = gettokens(cleantitle);
  const querymods = getmodifiers(title);
  let best = null;
  let bestscore = -9999;

  for (let i = 0; i < candidates.length; i += 1) {
    const item = candidates[i];
    if (!item || (!item.syncedLyrics && !item.plainLyrics)) continue;
    if (!isacceptablematch(item, title, artistlower, durationsec)) continue;

    let score = item.syncedLyrics ? 35 : 10;

    const candtitle = String(item.trackName || '');
    const candtokens = gettokens(removeparentheses(candtitle) || candtitle);
    const titlematch = tokenoverlap(titletokens, candtokens);
    score += Math.round(titlematch * 50);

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

    if (score > bestscore) {
      bestscore = score;
      best = item;
    }
  }

  return best;
}

export async function fetchlrcliblyrics(track, durationms, signal) {
  const title = track.title.trim();
  const artist = track.artist.trim();
  const album = track.album.trim();
  if (!title) return null;

  let durationsec = 0;
  if (durationms > 0) {
    durationsec = Math.round(durationms / 1000);
  }

  const cleantitle = removeparentheses(title) || title;
  const hints = gethintwords(title);
  let plainfallback = null;

  if (artist) {
    try {
      const params = new URLSearchParams({ track_name: title, artist_name: artist });
      if (album) params.set('album_name', album);
      // lrclib /api/get only accepts durations between 1 and 3600 seconds
      if (durationsec >= 1 && durationsec <= 3600) {
        params.set('duration', String(durationsec));
      }
      const exact = await fetchjson(`${lrclibbase}/get?${params}`, signal);
      if (exact && isacceptablematch(exact, title, artist.toLowerCase(), durationsec)) {
        if (exact.syncedLyrics) {
          const result = packagelyrics('lrclib', parselrc(exact.syncedLyrics), durationms);
          if (result && result.synced) return result;
        }
        if (exact.plainLyrics) {
          plainfallback = packagelyrics('lrclib', parselrc(exact.plainLyrics), durationms);
        }
      }
    } catch (err) {
      if (signal && signal.aborted) return null;
      console.warn(`lrclib /get failed for "${title}":`, err.message);
    }
  }

  const urls = [];
  if (hints.length > 0) {
    urls.push(`${lrclibbase}/search?${new URLSearchParams({ q: `${cleantitle} ${hints.join(' ')}` })}`);
  }
  if (artist) {
    urls.push(`${lrclibbase}/search?${new URLSearchParams({ track_name: cleantitle, artist_name: artist })}`);
    urls.push(`${lrclibbase}/search?${new URLSearchParams({ q: `${cleantitle} ${artist}` })}`);
  } else {
    urls.push(`${lrclibbase}/search?${new URLSearchParams({ q: cleantitle })}`);
  }

  for (let i = 0; i < urls.length; i += 1) {
    if (signal && signal.aborted) return null;
    try {
      const list = await fetchjson(urls[i], signal);
      const match = pickbestmatch(list, title, cleantitle, artist, hints, durationsec);
      if (!match) continue;
      if (match.syncedLyrics) {
        const result = packagelyrics('lrclib', parselrc(match.syncedLyrics), durationms);
        if (result && result.synced) return result;
      }
      if (!plainfallback && match.plainLyrics) {
        plainfallback = packagelyrics('lrclib', parselrc(match.plainLyrics), durationms);
      }
    } catch (err) {
      if (signal && signal.aborted) return null;
      console.warn(`lrclib search failed for "${title}":`, err.message);
    }
  }

  return plainfallback;
}
