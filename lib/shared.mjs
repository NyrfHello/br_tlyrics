export const retrycooldownms = 15000;
export const cjkcharregex =
  /[\u1100-\u11ff\u3040-\u30ff\u3130-\u318f\u3400-\u9fff\uac00-\ud7af\uff65-\uff9f]/g;
const cjkspacegapregex =
  /(?<=[\u3005\u3040-\u30ff\u3400-\u9fff\uff65-\uff9f])\s+(?=[\u3005\u3040-\u30ff\u3400-\u9fff\uff65-\uff9f])/g;

// collapse artificial spaces between word-synced japanese/chinese chars (keeps hangul spaced)
export function compactcjkspaces(text) {
  return String(text || '').replace(cjkspacegapregex, '');
}

const targetlangregex = /^[a-z]{2,3}(?:-[a-z]{2,4})?$/i;

export function normalizetargetlang(raw) {
  const text = String(raw || '').trim();
  if (!text || !targetlangregex.test(text)) return 'en';
  const parts = text.split('-');
  if (parts.length === 1) return parts[0].toLowerCase();
  const region =
    parts[1].length === 4
      ? parts[1][0].toUpperCase() + parts[1].slice(1).toLowerCase()
      : parts[1].toUpperCase();
  return `${parts[0].toLowerCase()}-${region}`;
}

export function istrustedsynced(parsed) {
  return Boolean(parsed && parsed.synced && parsed.lines.length >= 2);
}

export function lyricsfitduration(result, durationms) {
  if (!result || !result.synced || durationms <= 0 || result.paragraphs.length === 0) {
    return true;
  }
  const firstms = result.paragraphs[0].startms;
  const lastms = result.paragraphs[result.paragraphs.length - 1].startms;
  if (firstms >= durationms) return false;
  if (lastms > durationms + 15000) return false;
  return true;
}

// node 18-compatible replacement for AbortSignal.any([signal, AbortSignal.timeout(ms)])
export function createtimeoutsignal(timeoutms, parent) {
  const controller = new AbortController();
  const timer = setTimeout(() => {
    controller.abort(new Error('request timed out'));
  }, timeoutms);

  function onparentabort() {
    controller.abort(parent.reason);
  }

  if (parent) {
    if (parent.aborted) {
      clearTimeout(timer);
      controller.abort(parent.reason);
    } else {
      parent.addEventListener('abort', onparentabort, { once: true });
    }
  }

  function cleanup() {
    clearTimeout(timer);
    if (parent) {
      parent.removeEventListener('abort', onparentabort);
    }
  }

  return { signal: controller.signal, cleanup: cleanup };
}

export function parseretryafterms(headervalue, fallbackms) {
  if (!headervalue) return fallbackms;
  const seconds = Number(headervalue);
  if (Number.isFinite(seconds) && seconds > 0) {
    return Math.min(30 * 60 * 1000, Math.round(seconds * 1000));
  }
  const date = Date.parse(headervalue);
  if (Number.isFinite(date) && date > Date.now()) {
    return Math.min(30 * 60 * 1000, date - Date.now());
  }
  return fallbackms;
}
