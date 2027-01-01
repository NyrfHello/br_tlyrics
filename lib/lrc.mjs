import { cjkcharregex } from './shared.mjs';

const leadstampsregex = /^((?:\[\d{1,3}:[0-5]\d(?:\.\d{1,6})?\]\s*)+)/;
const linestampregex = /\[(\d{1,3}):([0-5]\d)(?:\.(\d{1,6}))?\]/g;
const wordstampregex = /<(\d{1,3}):([0-5]\d)(?:\.(\d{1,6}))?>/g;
const offsetregex = /^\[offset:\s*([+-]?\d+)\s*\]$/i;
const metaregex =
  /^\[(?:ti|ar|al|au|lr|length|by|offset|re|tool|ve|la|id|total|totaltime|total_time|albumartist|copyright|translator|encoding|hash|sign|qq|ge|x-[a-z0-9-]+):[^\]]*\]$/i;
const vocalistprefixregex = /^(?:v\d+|bg):\s*/i;
const instrumentalregex = /^(?:[♪♫♬♩🎵🎶🎼\s.…—–\-~]+|\[?\s*instrumental\s*\]?)$/iu;
const cjksingle = new RegExp(cjkcharregex.source);

function rawstamptoms(minutestext, secondstext, fractiontext, offsetms, shiftms) {
  const minutes = Number(minutestext);
  const seconds = Number(secondstext);
  let fractionms = 0;
  if (fractiontext) {
    fractionms = Math.round(Number(`0.${fractiontext}`) * 1000);
  }
  // standard lrc: positive [offset:+N] makes lyrics appear earlier (subtract offsetms)
  return minutes * 60000 + seconds * 1000 + fractionms - offsetms + (shiftms || 0);
}

function stamptoms(minutestext, secondstext, fractiontext, offsetms, shiftms) {
  return Math.max(0, rawstamptoms(minutestext, secondstext, fractiontext, offsetms, shiftms));
}

// parse inline word timestamps like: <00:09.175>moon, <00:10.375>a
function parsewordstamps(rawtext, linetimems, offsetms, shiftms) {
  const stamps = [];
  for (const match of rawtext.matchAll(wordstampregex)) {
    stamps.push(match);
  }
  if (stamps.length === 0) {
    return null;
  }

  const timedwords = [];
  let prevendedwithspace = true;
  let endtimems = linetimems;
  let lastwordtime = 0;
  let strippedprefix = false;

  function addwords(chunk, timems) {
    if (!chunk) {
      return;
    }

    let text = chunk;
    if (!strippedprefix && timedwords.length === 0) {
      const trimmedleading = text.trimStart();
      const withoutprefix = trimmedleading.replace(vocalistprefixregex, '');
      if (withoutprefix !== trimmedleading) {
        strippedprefix = true;
        text = withoutprefix;
      }
    }

    const startswithspace = /^\s/.test(text);
    const parts = text.split(/\s+/).filter(Boolean);

    if (parts.length === 0) {
      if (/\s$/.test(text)) {
        prevendedwithspace = true;
      }
      return;
    }

    strippedprefix = true;
    let startindex = 0;
    // glue latin syllable splits (like "ba<ts>by"), but keep spaceless cjk/hangul characters separate
    if (!startswithspace && !prevendedwithspace && timedwords.length > 0) {
      const prevtext = timedwords[timedwords.length - 1].text;
      const prevlast = prevtext[prevtext.length - 1];
      const nextfirst = parts[0][0];
      if (!cjksingle.test(prevlast) && !cjksingle.test(nextfirst)) {
        timedwords[timedwords.length - 1].text += parts[0];
        startindex = 1;
      }
    }

    const safe = Math.max(lastwordtime, timems);
    for (let i = startindex; i < parts.length; i += 1) {
      timedwords.push({ text: parts[i], timems: safe });
      lastwordtime = safe;
    }
    prevendedwithspace = /\s$/.test(text);
  }

  if (stamps[0].index > 0) {
    addwords(rawtext.slice(0, stamps[0].index), linetimems);
  }

  for (let i = 0; i < stamps.length; i += 1) {
    const stamp = stamps[i];
    const startindex = stamp.index + stamp[0].length;
    let endindex = rawtext.length;
    if (i + 1 < stamps.length) {
      endindex = stamps[i + 1].index;
    }
    const wordtime = stamptoms(stamp[1], stamp[2], stamp[3], offsetms, shiftms);
    if (wordtime > endtimems) {
      endtimems = wordtime;
    }
    addwords(rawtext.slice(startindex, endindex), wordtime);
  }

  if (timedwords.length === 0) {
    return null;
  }

  return { timedwords: timedwords, endtimems: endtimems };
}

function applybreakstamp(entries, endstamp) {
  let best = null;
  for (let i = 0; i < entries.length; i += 1) {
    if (entries[i].timems < endstamp) {
      if (!best || entries[i].timems >= best.timems) {
        best = entries[i];
      }
    }
  }
  if (best && endstamp > best.endtimems) {
    best.endtimems = endstamp;
  }
}

export function parselrc(rawtext) {
  if (!rawtext || typeof rawtext !== 'string') {
    return { synced: false, lines: [] };
  }

  const cleaned = rawtext.replace(/^\ufeff/, '').replace(/\r\n?/g, '\n');
  const rawlines = cleaned.split('\n');

  // first pass: apply [offset:...] file-wide per standard lrc
  let offsetms = 0;
  for (let i = 0; i < rawlines.length; i += 1) {
    const offsetmatch = rawlines[i].trim().match(offsetregex);
    if (offsetmatch) {
      offsetms = Number(offsetmatch[1]) || 0;
    }
  }

  let pendingblank = false;
  const entries = [];
  const plainlines = [];

  for (let i = 0; i < rawlines.length; i += 1) {
    const trimmed = rawlines[i].trim();
    if (!trimmed) {
      pendingblank = true;
      continue;
    }

    if (offsetregex.test(trimmed)) {
      continue;
    }

    const leadmatch = trimmed.match(leadstampsregex);
    if (!leadmatch) {
      if (!metaregex.test(trimmed)) {
        if (instrumentalregex.test(trimmed)) {
          pendingblank = true;
        } else {
          plainlines.push({ timems: 0, text: trimmed, blankbefore: pendingblank });
          pendingblank = false;
        }
      }
      continue;
    }

    const stamps = [];
    for (const match of leadmatch[1].matchAll(linestampregex)) {
      stamps.push(match);
    }

    const rawcontent = trimmed
      .slice(leadmatch[0].length)
      .trim()
      .replace(vocalistprefixregex, '')
      .trim();
    const cleantext = rawcontent
      .replace(wordstampregex, '')
      .replace(vocalistprefixregex, '')
      .replace(/\s+/g, ' ')
      .trim();

    if (!cleantext || instrumentalregex.test(cleantext)) {
      for (let j = 0; j < stamps.length; j += 1) {
        const endstamp = stamptoms(stamps[j][1], stamps[j][2], stamps[j][3], offsetms, 0);
        applybreakstamp(entries, endstamp);
      }
      pendingblank = true;
      continue;
    }

    // compute shiftms from unclamped raw timestamps so positive offsets don't skew chorus repeats
    const firstrawms = rawstamptoms(stamps[0][1], stamps[0][2], stamps[0][3], offsetms, 0);
    for (let j = 0; j < stamps.length; j += 1) {
      const s = stamps[j];
      const rawms = rawstamptoms(s[1], s[2], s[3], offsetms, 0);
      const timems = Math.max(0, rawms);
      const shiftms = rawms - firstrawms;
      const wordinfo = parsewordstamps(rawcontent, timems, offsetms, shiftms);
      const linetext = wordinfo
        ? wordinfo.timedwords.map((w) => w.text).join(' ')
        : cleantext;
      entries.push({
        timems: timems,
        text: linetext,
        timedwords: wordinfo ? wordinfo.timedwords : null,
        endtimems: wordinfo ? wordinfo.endtimems : 0,
        blankbefore: j === 0 ? pendingblank : false,
      });
    }
    pendingblank = false;
  }

  if (entries.length > 0) {
    let wasunsorted = false;
    for (let i = 1; i < entries.length; i += 1) {
      if (entries[i].timems < entries[i - 1].timems) {
        wasunsorted = true;
        break;
      }
    }
    entries.sort((a, b) => a.timems - b.timems);
    if (wasunsorted) {
      for (let i = 0; i < entries.length; i += 1) {
        entries[i].blankbefore = false;
      }
    }
    return { synced: true, lines: entries };
  }

  return { synced: false, lines: plainlines };
}
