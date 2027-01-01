export const retrycooldownms = 15000;
export const cjkcharregex =
  /[\u1100-\u11ff\u3040-\u30ff\u3130-\u318f\u3400-\u9fff\uac00-\ud7af\uff65-\uff9f]/g;

export function istrustedsynced(parsed) {
  return Boolean(parsed && parsed.synced && parsed.lines.length >= 2);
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
