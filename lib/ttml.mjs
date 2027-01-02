import { packagelyrics } from './paragraphs.mjs';
import { cjkcharregex, createtimeoutsignal, lyricsfitduration, parseretryafterms } from './shared.mjs';

const boidubase = 'https://lyrics-api.boidu.dev/getLyrics';
const boiducooldownms = 2 * 60 * 1000;
const cjksingle = new RegExp(cjkcharregex.source);

let boidublockeduntil = 0;

function safechar(codepoint, fallback) {
  return Number.isFinite(codepoint) && codepoint >= 0 && codepoint <= 0x10ffff
    ? String.fromCodePoint(codepoint)
    : fallback;
}

function decodexml(text) {
  return String(text || '')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&apos;|&#39;/g, "'")
    .replace(/&#x([0-9a-fA-F]+);/g, (m, hex) => safechar(parseInt(hex, 16), m))
    .replace(/&#(\d+);/g, (m, dec) => safechar(parseInt(dec, 10), m));
}

function getattribute(attrs, name) {
  const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const match = attrs.match(new RegExp(`(?:^|\\s)${escaped}\\s*=\\s*(?:"([^"]*)"|'([^']*)')`, 'i'));
  if (!match) return null;
  return decodexml(match[1] !== undefined ? match[1] : match[2]);
}

function parsettmltime(raw) {
  if (!raw || typeof raw !== 'string') return null;
  const trimmed = raw.trim();
  const unitmatch = trimmed.match(/^(\d+(?:\.\d+)?)(ms|s|m|h)?$/i);
  if (unitmatch) {
    const val = Number(unitmatch[1]);
    const unit = (unitmatch[2] || 's').toLowerCase();
    const scale = unit === 'ms' ? 1 : unit === 'm' ? 60000 : unit === 'h' ? 3600000 : 1000;
    return Number.isFinite(val) ? Math.max(0, Math.round(val * scale)) : null;
  }
  const parts = trimmed.split(':');
  if (parts.length !== 2 && parts.length !== 3) return null;
  let seconds = 0;
  for (let i = 0; i < parts.length; i += 1) {
    if (!/^\d+(?:\.\d+)?$/.test(parts[i])) return null;
    seconds = seconds * 60 + Number(parts[i]);
  }
  return Number.isFinite(seconds) ? Math.max(0, Math.round(seconds * 1000)) : null;
}

// walk span tags with a depth counter so nested backing-vocal spans (ttm:role="x-bg") never corrupt parsing
function parsepspantokens(inner, skipbg) {
  const tokens = [];
  const tagregex = /<\/?span\b[^>]*>/gi;
  let cursor = 0;
  let bgdepth = 0;
  const stack = [];
  let match;

  while ((match = tagregex.exec(inner)) !== null) {
    const between = inner.slice(cursor, match.index);
    if (between && bgdepth === 0) {
      const top = stack.length > 0 ? stack[stack.length - 1] : null;
      tokens.push({ text: between, beginms: top ? top.beginms : null, endms: top ? top.endms : null });
    }
    const tag = match[0];
    if (tag.startsWith('</')) {
      if (bgdepth > 0) {
        bgdepth -= 1;
      } else if (stack.length > 0) {
        stack.pop();
      }
    } else if (tag.endsWith('/>')) {
      // self-closing span carries no text
    } else {
      const role = getattribute(tag, 'ttm:role');
      if (bgdepth > 0 || (skipbg && role === 'x-bg')) {
        bgdepth += 1;
      } else {
        const beginms = parsettmltime(getattribute(tag, 'begin'));
        const endms = parsettmltime(getattribute(tag, 'end'));
        const prev = stack.length > 0 ? stack[stack.length - 1] : null;
        stack.push({
          beginms: beginms !== null ? beginms : (prev ? prev.beginms : null),
          endms: endms !== null ? endms : (prev ? prev.endms : null),
        });
      }
    }
    cursor = tagregex.lastIndex;
  }

  const tail = inner.slice(cursor);
  if (tail && bgdepth === 0) {
    tokens.push({ text: tail, beginms: null, endms: null });
  }
  return tokens;
}

function buildpline(inner, linestartms, lineendms, blankbefore, skipbg) {
  const tokens = parsepspantokens(inner, skipbg);
  let hastimedspan = false;
  for (let i = 0; i < tokens.length; i += 1) {
    if (tokens[i].beginms !== null) {
      hastimedspan = true;
      break;
    }
  }

  if (!hastimedspan) {
    const raw = tokens.map((t) => t.text).join('');
    const plain = decodexml(raw.replace(/<br\b[^>]*>/gi, ' ').replace(/<[^>]*>/g, ''))
      .replace(/\s+/g, ' ')
      .trim();
    if (!plain) return null;
    return {
      timems: linestartms,
      text: plain,
      timedwords: null,
      endtimems: lineendms > linestartms ? lineendms : 0,
      blankbefore: blankbefore,
    };
  }

  const timedwords = [];
  let prevendedwithspace = true;
  let lastwordtime = 0;
  let endtimems = lineendms > linestartms ? lineendms : linestartms;

  for (let i = 0; i < tokens.length; i += 1) {
    const cleaned = decodexml(tokens[i].text.replace(/<br\b[^>]*>/gi, ' ').replace(/<[^>]*>/g, ''));
    if (!cleaned) continue;

    if (tokens[i].endms !== null && tokens[i].endms > endtimems) {
      endtimems = tokens[i].endms;
    }
    if (tokens[i].beginms !== null && tokens[i].beginms > endtimems) {
      endtimems = tokens[i].beginms;
    }

    const startswithspace = /^\s/.test(cleaned);
    const parts = cleaned.split(/\s+/).filter(Boolean);
    if (parts.length === 0) {
      prevendedwithspace = true;
      continue;
    }

    let startindex = 0;
    // glue adjacent syllable spans (e.g. <span>ba</span><span>by</span>), keeping cjk/hangul separate
    if (!startswithspace && !prevendedwithspace && timedwords.length > 0) {
      const prevtext = timedwords[timedwords.length - 1].text;
      const prevlast = prevtext[prevtext.length - 1];
      const nextfirst = parts[0][0];
      if (!cjksingle.test(prevlast) && !cjksingle.test(nextfirst)) {
        timedwords[timedwords.length - 1].text += parts[0];
        startindex = 1;
      }
    }

    const rawtime = tokens[i].beginms !== null ? tokens[i].beginms : linestartms;
    const safe = Math.max(lastwordtime, rawtime);
    for (let j = startindex; j < parts.length; j += 1) {
      timedwords.push({ text: parts[j], timems: safe });
      lastwordtime = safe;
    }
    prevendedwithspace = /\s$/.test(cleaned);
  }

  if (timedwords.length === 0) return null;
  return {
    timems: linestartms,
    text: timedwords.map((w) => w.text).join(' '),
    timedwords: timedwords,
    endtimems: endtimems,
    blankbefore: blankbefore,
  };
}

export function parsettml(rawxml, durationms) {
  if (!rawxml || typeof rawxml !== 'string') {
    return { synced: false, lines: [] };
  }

  const bodymatch = rawxml.match(/<body\b([^>]*)>([\s\S]*?)<\/body>/i);
  if (!bodymatch) {
    return { synced: false, lines: [] };
  }

  const bodydurms = parsettmltime(getattribute(bodymatch[1], 'dur'));
  const targetdur = Number(durationms) || 0;
  if (targetdur > 0 && bodydurms !== null && Math.abs(bodydurms - targetdur) > 35000) {
    return { synced: false, lines: [] };
  }

  const bodyinner = bodymatch[2];
  const divmatches = [];
  for (const dm of bodyinner.matchAll(/<div\b[^>]*>([\s\S]*?)<\/div>/gi)) {
    divmatches.push(dm[1]);
  }
  const sections = divmatches.length > 0 ? divmatches : [bodyinner];
  const lines = [];

  for (let s = 0; s < sections.length; s += 1) {
    const section = sections[s];
    let firstinsection = true;
    for (const pm of section.matchAll(/<p\b([^>]*)>([\s\S]*?)<\/p>/gi)) {
      const beginms = parsettmltime(getattribute(pm[1], 'begin'));
      if (beginms === null) continue;
      const rawend = parsettmltime(getattribute(pm[1], 'end'));
      const endms = rawend !== null ? rawend : 0;
      const blankbefore = firstinsection && lines.length > 0;
      // drop overlapping backing vocals when main text exists, keep them on bg-only lines
      const entry = buildpline(pm[2], beginms, endms, blankbefore, true)
        || buildpline(pm[2], beginms, endms, blankbefore, false);
      if (entry) {
        lines.push(entry);
        firstinsection = false;
      }
    }
  }

  if (lines.length === 0) {
    return { synced: false, lines: [] };
  }

  let wasunsorted = false;
  for (let i = 1; i < lines.length; i += 1) {
    if (lines[i].timems < lines[i - 1].timems) {
      wasunsorted = true;
      break;
    }
  }
  lines.sort((a, b) => a.timems - b.timems);
  if (wasunsorted) {
    for (let i = 0; i < lines.length; i += 1) {
      lines[i].blankbefore = false;
    }
  }
  return { synced: true, lines: lines };
}

function cleanartistname(artist) {
  return String(artist || '')
    .replace(/^official\s+/i, '')
    .replace(/\s*(?:-\s*topic|vevo)$/i, '')
    .trim();
}

export async function fetchboidulyrics(track, durationms, signal) {
  const title = String((track && track.title) || '').trim();
  const rawartist = String((track && track.artist) || '').trim();
  const artist = cleanartistname(rawartist) || rawartist;
  const album = String((track && track.album) || '').trim();
  if (!title || !artist) return null;
  if (Date.now() < boidublockeduntil) return null;

  const params = new URLSearchParams({ s: title, a: artist });
  if (album) params.set('album', album);
  const dursec = durationms > 0 ? Math.round(durationms / 1000) : 0;
  if (dursec > 0) params.set('duration', String(dursec));

  const merged = createtimeoutsignal(5000, signal);
  try {
    const response = await fetch(`${boidubase}?${params}`, { signal: merged.signal });
    // 401 means this track isn't cached server-side; fall back silently to lrclib
    if (response.status === 401 || response.status === 404) {
      return null;
    }
    if (response.status === 429 || response.status === 503) {
      boidublockeduntil = Date.now() + parseretryafterms(response.headers.get('retry-after'), boiducooldownms);
      return null;
    }
    if (!response.ok) {
      return null;
    }
    const data = await response.json();
    if (!data || typeof data.ttml !== 'string' || !data.ttml.trim()) {
      return null;
    }
    const parsed = parsettml(data.ttml, durationms);
    const packaged = packagelyrics('ttml', parsed, durationms);
    if (!packaged || !packaged.synced || !lyricsfitduration(packaged, durationms)) {
      return null;
    }
    return packaged;
  } catch (err) {
    if (signal && signal.aborted) return null;
    console.warn(`boidu lyrics lookup failed for "${title}":`, err.message);
    return null;
  } finally {
    merged.cleanup();
  }
}
