import { MUSIC_NOTE } from './constants.js';

let liveState = null;
let liveTrackId = null;
let livePosMs = 0;
let liveSyncedAt = 0;
let lastRawServerPos = null;
let lastFreshTickAt = 0;
let pollInFlight = false;

export function hasLivePlayer() {
  return Boolean(liveState && liveState.hasPlayer);
}

export function getCurrentTrackId() {
  if (!liveState || !liveState.hasPlayer || !liveState.track) {
    return '';
  }
  return liveState.track.id || '';
}

function getLivePositionMs(now) {
  if (!liveState || liveState.status !== 'Playing') {
    return livePosMs;
  }
  const passed = Math.max(0, now - liveSyncedAt);
  return livePosMs + passed;
}

function getFallbackSymbol(idleMode) {
  if (idleMode === 'dots') {
    return '...';
  }
  return MUSIC_NOTE;
}

function formatSourceLabel(lyrics, syncOffsetMs) {
  let label = lyrics.source || 'live';
  if (lyrics.wordSynced) {
    label += ' · word';
  }
  if (syncOffsetMs !== 0) {
    const sign = syncOffsetMs > 0 ? '+' : '';
    label += ` ${sign}${syncOffsetMs}ms`;
  }
  return label;
}

export function getLiveDisplay(now, idleMode, syncOffsetMs) {
  if (!hasLivePlayer()) return null;

  const posMs = Math.max(0, getLivePositionMs(now) + syncOffsetMs);
  const track = liveState.track || {};
  const title = track.title || '';
  const artist = track.artist || '';
  const showTitle = idleMode === 'title';
  const fallback = getFallbackSymbol(idleMode);
  const lyrics = liveState.lyrics;

  let hudTrack = '';
  if (showTitle) {
    hudTrack = artist ? `${title} — ${artist}` : title;
  }

  // 1. Lyrics are still loading
  if (!lyrics || lyrics.status === 'loading') {
    return {
      source: 'loading',
      hudTrack: hudTrack,
      text: showTitle && title ? title : 'loading',
      single: null,
      blockKey: null,
    };
  }

  // 2. Instrumental or no lyrics found
  if (lyrics.status === 'none' || !lyrics.paragraphs || lyrics.paragraphs.length === 0) {
    return {
      source: 'no lyrics',
      hudTrack: hudTrack,
      text: fallback,
      single: true,
      blockKey: null,
    };
  }

  const source = formatSourceLabel(lyrics, syncOffsetMs);
  const paragraphs = lyrics.paragraphs;

  // 3. Plain unsynced lyrics: spread paragraphs evenly across the song length
  if (!lyrics.synced) {
    const duration = liveState.durationMs > 0 ? liveState.durationMs : paragraphs.length * 6000;
    const ratio = posMs / duration;
    const index = Math.min(paragraphs.length - 1, Math.floor(ratio * paragraphs.length));

    const plainWords = [];
    for (let i = 0; i < paragraphs[index].words.length; i += 1) {
      plainWords.push(paragraphs[index].words[i].text);
    }
    return {
      source: source,
      hudTrack: hudTrack,
      text: plainWords.join(' '),
      single: null,
      blockKey: `${track.id || ''}::u::${index}`,
    };
  }

  // 4. Intro before the first lyric starts
  if (posMs < paragraphs[0].startMs) {
    if (showTitle && title) {
      return { source: source, hudTrack: hudTrack, text: title, single: null, blockKey: null };
    }
    return { source: source, hudTrack: hudTrack, text: fallback, single: true, blockKey: null };
  }

  // 5. Find the current paragraph
  let activeIndex = 0;
  for (let i = 0; i < paragraphs.length; i += 1) {
    if (paragraphs[i].startMs <= posMs) {
      activeIndex = i;
    } else {
      break;
    }
  }

  const active = paragraphs[activeIndex];
  const next = paragraphs[activeIndex + 1];

  // 6. Instrumental break (skip tiny gaps under 2s so it doesn't blink)
  const longGap = !next || next.startMs - active.endMs >= 2000;
  if (posMs > active.endMs && longGap) {
    return { source: source, hudTrack: hudTrack, text: fallback, single: true, blockKey: null };
  }

  // 7. Show all words whose time has arrived
  const visibleWords = [];
  for (let i = 0; i < active.words.length; i += 1) {
    if (active.words[i].timeMs <= posMs) {
      visibleWords.push(active.words[i].text);
    } else {
      break;
    }
  }

  return {
    source: source,
    hudTrack: hudTrack,
    text: visibleWords.join(' '),
    single: null,
    blockKey: `${track.id || ''}::s::${activeIndex}`,
  };
}

export async function pollLiveState(onUpdate, onOffline) {
  if (pollInFlight) return;
  pollInFlight = true;

  try {
    const startedAt = performance.now();
    const response = await fetch('/api/state', { cache: 'no-store' });
    if (!response.ok) return;

    const next = await response.json();
    const finishedAt = performance.now();
    const halfRoundTrip = Math.max(0, finishedAt - startedAt) / 2;

    if (!next.hasPlayer) {
      liveTrackId = null;
      livePosMs = 0;
      lastRawServerPos = null;
      liveState = next;
      liveSyncedAt = finishedAt;
      onUpdate();
      return;
    }

    const nextTrackId = (next.track && next.track.id) || '';
    const sameSongPlaying =
      liveTrackId === nextTrackId &&
      liveState &&
      liveState.status === 'Playing' &&
      next.status === 'Playing';

    // Audacious only updates MPRIS position every ~250ms; skip stale repeated ticks
    const isDuplicateTick =
      sameSongPlaying &&
      lastRawServerPos !== null &&
      next.positionMs === lastRawServerPos &&
      finishedAt - lastFreshTickAt < 600;

    if (isDuplicateTick) {
      liveState = next;
      onUpdate();
      return;
    }

    let serverPos = next.positionMs;
    if (next.status === 'Playing') {
      serverPos += halfRoundTrip;
    }

    let predictedPos = serverPos;
    if (hasLivePlayer()) {
      predictedPos = getLivePositionMs(finishedAt);
    }

    const drift = serverPos - predictedPos;
    if (!sameSongPlaying || Math.abs(drift) >= 400 || drift > 0) {
      livePosMs = serverPos;
    } else if (drift < -40) {
      // Gently pull back if our smooth clock crept ahead, without snapping hard
      livePosMs = predictedPos + drift * 0.25;
    } else {
      livePosMs = predictedPos;
    }

    liveTrackId = nextTrackId;
    lastRawServerPos = next.positionMs;
    lastFreshTickAt = finishedAt;
    liveState = next;
    liveSyncedAt = finishedAt;
    onUpdate();
  } catch {
    onOffline();
  } finally {
    pollInFlight = false;
  }
}
