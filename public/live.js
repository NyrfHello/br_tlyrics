import { musicnote } from './constants.js';

const fetchtimeoutms = 4000;
const cjkspacegapregex =
  /(?<=[\u3005\u3040-\u30ff\u3400-\u9fff\uff65-\uff9f])\s+(?=[\u3005\u3040-\u30ff\u3400-\u9fff\uff65-\uff9f])/g;

let livestate = null;
let livetrackid = null;
let lastreadytrackid = null;
let lastreadylyrics = null;
let liveposms = 0;
let livesyncedat = 0;
let lastrawserverpos = null;
let lastfreshtickat = 0;
let lastbootid = null;
let lastseq = 0;
let pollinflight = false;
let pendingpoll = null;
let consecutiveerrors = 0;
let serveroffline = false;

export function hasliveplayer() {
  return Boolean(livestate && livestate.hasplayer);
}

export function isserveroffline() {
  return serveroffline;
}

export function getcurrenttrackid() {
  if (!livestate || !livestate.hasplayer || !livestate.track) {
    return '';
  }
  return livestate.track.id || '';
}

function getlivepositionms(now) {
  if (!livestate || livestate.status !== 'Playing' || serveroffline) {
    return liveposms;
  }
  const passed = Math.max(0, now - livesyncedat);
  return liveposms + passed;
}

function getfallbacksymbol(idlemode) {
  if (idlemode === 'dots') {
    return '...';
  }
  return musicnote;
}

function formatsourcelabel(lyrics, syncoffsetms) {
  let label = lyrics.source || 'live';
  if (lyrics.wordsynced) {
    label += ' · word';
  }
  if (lyrics.textmode === 'romaji') {
    label += lyrics.quotafinished ? ' · romaji (limit)' : ' · romaji';
  } else if (lyrics.textmode === 'translation') {
    const code = (lyrics.targetlang || 'en').toLowerCase();
    label += lyrics.quotafinished ? ` · ${code} (limit)` : ` · ${code}`;
  }
  if (serveroffline) {
    label += ' · offline';
  }
  if (syncoffsetms !== 0) {
    const sign = syncoffsetms > 0 ? '+' : '';
    label += ` ${sign}${syncoffsetms}ms`;
  }
  return label;
}

function findunsyncedparagraph(paragraphs, posms, durationms) {
  let totalwords = 0;
  for (let i = 0; i < paragraphs.length; i += 1) {
    totalwords += Math.max(1, paragraphs[i].words.length);
  }
  const duration = durationms > 0 ? durationms : totalwords * 600;
  const target = Math.min(totalwords, Math.max(0, (posms / duration) * totalwords));
  let seen = 0;
  for (let i = 0; i < paragraphs.length; i += 1) {
    seen += Math.max(1, paragraphs[i].words.length);
    if (target < seen) {
      return i;
    }
  }
  return paragraphs.length - 1;
}

export function getlivedisplay(now, idlemode, syncoffsetms) {
  if (!hasliveplayer()) return null;

  const posms = Math.max(0, getlivepositionms(now) + syncoffsetms);
  const track = livestate.track || {};
  const title = track.title || '';
  const artist = track.artist || '';
  const showtitle = idlemode === 'title';
  const fallback = getfallbacksymbol(idlemode);
  const rawlyrics = livestate.lyrics;
  const isloadingnext = Boolean(
    rawlyrics &&
    rawlyrics.status === 'loading' &&
    lastreadylyrics &&
    lastreadytrackid === track.id,
  );
  const lyrics = isloadingnext ? lastreadylyrics : rawlyrics;

  let hudtrack = '';
  if (showtitle) {
    hudtrack = artist ? `${title} — ${artist}` : title;
  }

  // 1. lyrics are still loading (only show title/loading when there are no lyrics on screen yet)
  if (!lyrics || lyrics.status === 'loading') {
    return {
      source: serveroffline ? 'offline' : 'loading',
      hudtrack: hudtrack,
      text: showtitle && title ? title : 'loading',
      single: null,
      blockkey: null,
    };
  }

  // 2. instrumental or no lyrics found
  if (lyrics.status === 'none' || !lyrics.paragraphs || lyrics.paragraphs.length === 0) {
    return {
      source: serveroffline ? 'no lyrics · offline' : 'no lyrics',
      hudtrack: hudtrack,
      text: fallback,
      single: true,
      blockkey: null,
    };
  }

  let source = formatsourcelabel(lyrics, syncoffsetms);
  if (isloadingnext) {
    source += rawlyrics.source === 'en' || rawlyrics.targetlang ? ' · translating' : ' · loading';
  }
  const paragraphs = lyrics.paragraphs;

  // 3. plain unsynced lyrics: spread paragraphs proportionally by word count
  if (!lyrics.synced) {
    const index = findunsyncedparagraph(paragraphs, posms, livestate.durationms);
    const plainwords = [];
    for (let i = 0; i < paragraphs[index].words.length; i += 1) {
      plainwords.push(paragraphs[index].words[i].text);
    }
    return {
      source: source,
      hudtrack: hudtrack,
      text: plainwords.join(' '),
      single: null,
      blockkey: `${track.id || ''}::u::${index}`,
    };
  }

  // 4. intro before the first lyric starts
  if (posms < paragraphs[0].startms) {
    if (showtitle && title) {
      return { source: source, hudtrack: hudtrack, text: title, single: null, blockkey: null };
    }
    return { source: source, hudtrack: hudtrack, text: fallback, single: true, blockkey: null };
  }

  // 5. find the latest paragraph whose startms has arrived (scan all so out-of-order data never locks)
  let activeindex = 0;
  let beststart = paragraphs[0].startms;
  for (let i = 1; i < paragraphs.length; i += 1) {
    if (paragraphs[i].startms <= posms && paragraphs[i].startms >= beststart) {
      activeindex = i;
      beststart = paragraphs[i].startms;
    }
  }

  const active = paragraphs[activeindex];
  const next = paragraphs[activeindex + 1];

  // 6. instrumental break (skip gaps under 5s so mid-verse breaths and vocal holds don't flash the note)
  const longgap = !next || next.startms - active.endms >= 5000;
  if (posms > active.endms && longgap) {
    return { source: source, hudtrack: hudtrack, text: fallback, single: true, blockkey: null };
  }

  // 7. show all words whose time has arrived (no early break if a stray timestamp is out of order)
  const visiblewords = [];
  for (let i = 0; i < active.words.length; i += 1) {
    if (active.words[i].timems <= posms) {
      visiblewords.push(active.words[i].text);
    }
  }

  if (visiblewords.length === 0) {
    if (showtitle && title) {
      return { source: source, hudtrack: hudtrack, text: title, single: null, blockkey: null };
    }
    return { source: source, hudtrack: hudtrack, text: fallback, single: true, blockkey: null };
  }

  return {
    source: source,
    hudtrack: hudtrack,
    text: visiblewords.join(' ').replace(cjkspacegapregex, ''),
    single: null,
    blockkey: `${track.id || ''}::s::${activeindex}`,
  };
}

function rememberreadylyrics(trackid, lyrics) {
  if (trackid !== lastreadytrackid) {
    lastreadytrackid = trackid;
    lastreadylyrics = null;
  }
  if (lyrics && lyrics.status === 'ready') {
    lastreadylyrics = lyrics;
  }
}

function recorderror(onoffline) {
  consecutiveerrors += 1;
  if (!serveroffline && consecutiveerrors >= 3) {
    // snapshot current extrapolated position before stopping clock so display doesn't jump backward
    const now = performance.now();
    liveposms = getlivepositionms(now);
    livesyncedat = now;
    serveroffline = true;
  }
  onoffline();
}

export async function polllivestate(textmode, onupdate, onoffline, targetlang) {
  if (pollinflight) {
    pendingpoll = { textmode: textmode, onupdate: onupdate, onoffline: onoffline, targetlang: targetlang };
    return;
  }
  pollinflight = true;

  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), fetchtimeoutms);
  let haderror = false;

  try {
    const startedat = performance.now();
    let query = '';
    if (textmode && textmode !== 'normal') {
      const params = new URLSearchParams({ mode: textmode });
      if (textmode === 'translation' && targetlang) {
        params.set('tl', targetlang);
      }
      query = `?${params}`;
    }
    const response = await fetch(`/api/state${query}`, { cache: 'no-store', signal: controller.signal });
    if (!response.ok) {
      haderror = true;
      recorderror(onoffline);
      return;
    }

    const next = await response.json();
    const finishedat = performance.now();
    const wasoffline = serveroffline;
    consecutiveerrors = 0;
    serveroffline = false;

    if (next.bootid !== undefined && next.bootid !== lastbootid) {
      lastbootid = next.bootid;
      lastseq = 0;
    }
    if (typeof next.seq === 'number' && next.seq < lastseq) {
      return;
    }
    if (typeof next.seq === 'number') {
      lastseq = next.seq;
    }

    if (!next.hasplayer) {
      livetrackid = null;
      lastreadytrackid = null;
      lastreadylyrics = null;
      liveposms = 0;
      lastrawserverpos = null;
      livestate = next;
      livesyncedat = finishedat;
      onupdate();
      return;
    }

    if (typeof next.positionms !== 'number' || !Number.isFinite(next.positionms)) {
      haderror = true;
      recorderror(onoffline);
      return;
    }

    const nexttrackid = (next.track && next.track.id) || '';
    const samesongplaying =
      !wasoffline &&
      livetrackid === nexttrackid &&
      livestate &&
      livestate.status === 'Playing' &&
      next.status === 'Playing';

    // audacious updates mpris position in ~250ms steps; skip repeated non-zero ticks briefly
    const isduplicatetick =
      !next.precise &&
      samesongplaying &&
      next.positionms > 0 &&
      lastrawserverpos !== null &&
      next.positionms === lastrawserverpos &&
      finishedat - lastfreshtickat < 450;

    if (isduplicatetick) {
      rememberreadylyrics(nexttrackid, next.lyrics);
      livestate = next;
      onupdate();
      return;
    }

    const halfroundtrip = Math.max(0, finishedat - startedat) / 2;
    const sampleoffset =
      typeof next.readms === 'number' && Number.isFinite(next.readms)
        ? Math.min(250, Math.max(0, next.readms))
        : Math.min(200, halfroundtrip);

    let serverpos = next.positionms;
    if (next.status === 'Playing') {
      serverpos += sampleoffset;
    }

    let predictedpos = serverpos;
    if (!wasoffline && hasliveplayer()) {
      predictedpos = getlivepositionms(finishedat);
    }

    const drift = serverpos - predictedpos;
    if (next.precise) {
      if (!samesongplaying || Math.abs(drift) >= 150) {
        liveposms = serverpos;
      } else if (Math.abs(drift) > 40) {
        liveposms = predictedpos + drift * 0.5;
      } else {
        liveposms = predictedpos;
      }
    } else if (!samesongplaying || Math.abs(drift) >= 600) {
      // deadzone matches ~250ms quantized mpris ticks so words never jitter or flash backward
      liveposms = serverpos;
    } else if (drift > 180) {
      liveposms = predictedpos + drift * 0.35;
    } else if (drift < -280) {
      liveposms = predictedpos + drift * 0.2;
    } else {
      liveposms = predictedpos;
    }

    livetrackid = nexttrackid;
    rememberreadylyrics(nexttrackid, next.lyrics);
    lastrawserverpos = next.positionms;
    lastfreshtickat = finishedat;
    livestate = next;
    livesyncedat = finishedat;
    onupdate();
  } catch {
    haderror = true;
    recorderror(onoffline);
  } finally {
    clearTimeout(timer);
    pollinflight = false;
    const queued = pendingpoll;
    pendingpoll = null;
    // drop queued poll after an error so the regular interval handles backoff
    if (queued && !haderror) {
      polllivestate(queued.textmode, queued.onupdate, queued.onoffline, queued.targetlang);
    }
  }
}

export async function sendplayercontrol(action, textmode, onupdate, onoffline, targetlang) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), fetchtimeoutms);
  try {
    const res = await fetch('/api/control', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action: action }),
      cache: 'no-store',
      signal: controller.signal,
    });
    if (res.ok) {
      polllivestate(textmode, onupdate, onoffline, targetlang);
    } else {
      console.warn(`control "${action}" failed: http ${res.status}`);
    }
  } catch {
    recorderror(onoffline);
  } finally {
    clearTimeout(timer);
  }
}
