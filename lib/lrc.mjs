const LINE_STAMP_REGEX = /\[(\d{1,3}):(\d{2})(?:\.(\d{1,3}))?\]/g;
const WORD_STAMP_REGEX = /<(\d{1,3}):(\d{2})(?:\.(\d{1,3}))?>/g;
const OFFSET_REGEX = /^\[offset:\s*([+-]?\d+)\s*\]$/i;
const META_REGEX = /^\[[a-z]{2,8}:[^\]]*\]$/i;
const VOCALIST_PREFIX_REGEX = /^(?:v\d+|bg):\s*/i;

function stampToMs(minutesText, secondsText, fractionText, offsetMs) {
  const minutes = Number(minutesText);
  const seconds = Number(secondsText);
  let fractionMs = 0;
  if (fractionText) {
    fractionMs = Number(fractionText.padEnd(3, '0'));
  }
  const total = minutes * 60000 + seconds * 1000 + fractionMs + offsetMs;
  if (total < 0) {
    return 0;
  }
  return total;
}

// Parse inline word timestamps like: <00:09.175>Moon, <00:10.375>a
function parseWordStamps(rawText, lineTimeMs, offsetMs) {
  const stamps = [];
  for (const match of rawText.matchAll(WORD_STAMP_REGEX)) {
    stamps.push(match);
  }
  if (stamps.length === 0) {
    return null;
  }

  const timedWords = [];
  let prevEndedWithSpace = true;

  function addWords(chunk, timeMs) {
    if (!chunk) {
      return;
    }

    const startsWithSpace = /^\s/.test(chunk);
    const parts = chunk.split(/\s+/).filter(Boolean);

    if (parts.length === 0) {
      if (/\s$/.test(chunk)) {
        prevEndedWithSpace = true;
      }
      return;
    }

    let startIndex = 0;
    // Glue syllable-split chunks (like "ba<ts>by" or "fore<ts>ver,") back into one word
    if (!startsWithSpace && !prevEndedWithSpace && timedWords.length > 0) {
      timedWords[timedWords.length - 1].text += parts[0];
      startIndex = 1;
    }

    for (let i = startIndex; i < parts.length; i += 1) {
      timedWords.push({ text: parts[i], timeMs: timeMs });
    }
    prevEndedWithSpace = /\s$/.test(chunk);
  }

  // Words before the first inline stamp start at the line timestamp
  if (stamps[0].index > 0) {
    addWords(rawText.slice(0, stamps[0].index), lineTimeMs);
  }

  for (let i = 0; i < stamps.length; i += 1) {
    const stamp = stamps[i];
    const startIndex = stamp.index + stamp[0].length;
    let endIndex = rawText.length;
    if (i + 1 < stamps.length) {
      endIndex = stamps[i + 1].index;
    }
    const wordTime = stampToMs(stamp[1], stamp[2], stamp[3], offsetMs);
    addWords(rawText.slice(startIndex, endIndex), Math.max(lineTimeMs, wordTime));
  }

  if (timedWords.length === 0) {
    return null;
  }

  const lastStamp = stamps[stamps.length - 1];
  const trailingText = rawText.slice(lastStamp.index + lastStamp[0].length).trim();
  let endTimeMs = Math.max(lineTimeMs, timedWords[timedWords.length - 1].timeMs);
  if (!trailingText) {
    const stampEnd = stampToMs(lastStamp[1], lastStamp[2], lastStamp[3], offsetMs);
    endTimeMs = Math.max(endTimeMs, stampEnd);
  }

  return { timedWords: timedWords, endTimeMs: endTimeMs };
}

export function parseLrc(rawText) {
  if (!rawText || typeof rawText !== 'string') {
    return { synced: false, lines: [] };
  }

  const rawLines = rawText.replace(/\r\n?/g, '\n').split('\n');
  let offsetMs = 0;
  let pendingBlank = false;
  const entries = [];
  const plainLines = [];

  for (let i = 0; i < rawLines.length; i += 1) {
    const trimmed = rawLines[i].trim();
    if (!trimmed) {
      pendingBlank = true;
      continue;
    }

    const offsetMatch = trimmed.match(OFFSET_REGEX);
    if (offsetMatch) {
      offsetMs = Number(offsetMatch[1]) || 0;
      continue;
    }

    const stamps = [];
    for (const match of trimmed.matchAll(LINE_STAMP_REGEX)) {
      stamps.push(match);
    }

    if (stamps.length === 0) {
      if (!META_REGEX.test(trimmed)) {
        plainLines.push(trimmed);
      }
      continue;
    }

    // Strip [mm:ss] stamps and Apple Music vocalist prefixes like "v1:" or "bg:"
    const rawContent = trimmed
      .replace(LINE_STAMP_REGEX, '')
      .trim()
      .replace(VOCALIST_PREFIX_REGEX, '')
      .trim();
    const cleanText = rawContent.replace(WORD_STAMP_REGEX, '').replace(/\s+/g, ' ').trim();

    if (!cleanText) {
      pendingBlank = true;
      continue;
    }

    for (let j = 0; j < stamps.length; j += 1) {
      const s = stamps[j];
      const timeMs = stampToMs(s[1], s[2], s[3], offsetMs);
      const wordInfo = parseWordStamps(rawContent, timeMs, offsetMs);
      entries.push({
        timeMs: timeMs,
        text: cleanText,
        timedWords: wordInfo ? wordInfo.timedWords : null,
        endTimeMs: wordInfo ? wordInfo.endTimeMs : 0,
        blankBefore: pendingBlank,
      });
    }
    pendingBlank = false;
  }

  if (entries.length > 0) {
    entries.sort((a, b) => a.timeMs - b.timeMs);
    return { synced: true, lines: entries };
  }

  const lines = [];
  for (let i = 0; i < plainLines.length; i += 1) {
    lines.push({ timeMs: 0, text: plainLines[i], blankBefore: false });
  }
  return { synced: false, lines: lines };
}
