import { cjkcharregex, istrustedsynced } from './shared.mjs';

const breathpunctuation = ['~', '...', ',', ';', ':', '—', '–', '-'];
const nonlatinletterregex = /[\u0370-\u04ff\u0590-\u06ff\u0900-\u0e7f]/g;
const vowelgroupregex = /[aeiouy]+/gi;
const repeatedletterregex = /([a-z])\1{2,}/gi;

// rough spoken syllable count across latin, accented latin, cjk, hangul, and other scripts
function countsyllables(word) {
  const cjkmatches = word.match(cjkcharregex);
  const cjkcount = cjkmatches ? cjkmatches.length : 0;

  const nonlatinmatches = word.match(nonlatinletterregex);
  const nonlatincount = nonlatinmatches ? Math.ceil(nonlatinmatches.length / 2.5) : 0;

  const normalized = word.normalize('NFD').replace(/[\u0300-\u036f]/g, '');
  const lettersonly = normalized.toLowerCase().replace(/[^a-z]/g, '');
  let latincount = 0;

  if (lettersonly) {
    const vowelgroups = lettersonly.match(vowelgroupregex);
    latincount = vowelgroups ? vowelgroups.length : 1;

    // subtract silent trailing ascii "e" (like "like", "time"), not accented "é", "le", or "ee"
    const rawlower = word.toLowerCase().replace(/[^a-z\u00c0-\u024f]/g, '');
    if (
      lettersonly.length >= 4 &&
      rawlower.endsWith('e') &&
      !lettersonly.endsWith('le') &&
      !lettersonly.endsWith('ee') &&
      latincount > 1
    ) {
      latincount -= 1;
    }

    // give extra hold time for stretched vowels like "iiiiiiiii~" or "timeee"
    const repeats = lettersonly.match(repeatedletterregex);
    if (repeats) {
      for (let i = 0; i < repeats.length; i += 1) {
        latincount += Math.floor((repeats[i].length - 1) / 2);
      }
    }
  }

  return Math.max(1, cjkcount + nonlatincount + latincount);
}

export function getwordweight(word) {
  if (!/[\p{L}\p{N}]/u.test(word)) {
    return 1;
  }
  let weight = countsyllables(word);
  for (let i = 0; i < breathpunctuation.length; i += 1) {
    if (word.endsWith(breathpunctuation[i])) {
      weight += 1;
      break;
    }
  }
  return weight;
}

function splitintowords(text) {
  const parts = text.split(/\s+/);
  const words = [];
  for (let i = 0; i < parts.length; i += 1) {
    if (parts[i]) {
      words.push(parts[i]);
    }
  }
  return words;
}

function visualcharcount(text) {
  const matches = text.match(cjkcharregex);
  const cjk = matches ? matches.length : 0;
  return text.length + cjk;
}

function shouldstartnewparagraph(current, line, prevvocalendms, newwordcount, newcharcount) {
  if (!current) return true;
  if (line.blankbefore) return true;
  // split into a new paragraph on >= 1s vocal gaps (live.js only shows ♫ on >= 5s gaps)
  if (prevvocalendms !== null && line.timems - prevvocalendms >= 1000) return true;
  if (current.linecount >= 3) return true;
  if (current.words.length + newwordcount > 18) return true;
  if (current.charcount + newcharcount > 44) return true;
  return false;
}

function estimatelinewords(words, linetimems, rawspan) {
  let totalweight = 0;
  let totalsyllables = 0;
  const weights = [];
  for (let i = 0; i < words.length; i += 1) {
    totalsyllables += countsyllables(words[i]);
    const w = getwordweight(words[i]);
    weights.push(w);
    totalweight += w;
  }

  if (rawspan <= 0) {
    const instant = [];
    for (let i = 0; i < words.length; i += 1) {
      instant.push({ text: words[i], timems: linetimems });
    }
    return { timedwords: instant, vocalendms: linetimems };
  }

  // keep dense lines inside the gap and prevent short lines from stretching across long silences
  const gapmargin = Math.min(120, Math.floor(rawspan * 0.25));
  const usablespan = Math.max(0, rawspan - gapmargin);
  const desiredspan = Math.min(
    totalsyllables * 450,
    Math.max(totalsyllables * 320, Math.round(rawspan * 0.8)),
  );
  const revealspan = Math.min(usablespan, desiredspan);

  const result = [];
  let weightsofar = 0;
  for (let i = 0; i < words.length; i += 1) {
    const offset = (weightsofar / totalweight) * revealspan;
    result.push({
      text: words[i],
      timems: Math.round(linetimems + offset),
    });
    weightsofar += weights[i];
  }

  return {
    timedwords: result,
    vocalendms: linetimems + revealspan,
  };
}

function estimatetotalsyllables(words) {
  let total = 0;
  for (let i = 0; i < words.length; i += 1) {
    total += countsyllables(words[i]);
  }
  return total;
}

function buildsyncedparagraphs(lines, durationms) {
  const paragraphs = [];
  let current = null;
  let prevvocalendms = null;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    const words = splitintowords(line.text);
    if (words.length === 0) continue;

    const hasnext = i + 1 < lines.length;
    let rawspan;
    if (hasnext) {
      rawspan = Math.max(0, lines[i + 1].timems - line.timems);
    } else if (durationms > line.timems) {
      rawspan = durationms - line.timems;
    } else if (line.timedwords) {
      const lastend = Math.max(line.timems, line.endtimems || line.timedwords[line.timedwords.length - 1].timems);
      rawspan = Math.max(4000, lastend - line.timems + 2500);
    } else {
      rawspan = estimatetotalsyllables(words) * 450 + 2500;
    }

    const nextms = line.timems + rawspan;

    const linecharcount = visualcharcount(line.text);
    if (shouldstartnewparagraph(current, line, prevvocalendms, words.length, linecharcount)) {
      current = {
        startms: line.timems,
        endms: line.timems,
        blankbefore: Boolean(line.blankbefore),
        linecount: 0,
        charcount: 0,
        words: [],
        lines: [],
      };
      paragraphs.push(current);
    }

    let vocalendms = line.timems;
    const prevwordms = current.words.length > 0 ? current.words[current.words.length - 1].timems : 0;
    const prevparastartms =
      paragraphs.length >= 2 ? paragraphs[paragraphs.length - 2].startms : 0;
    const minwordms = Math.max(prevwordms, prevparastartms);

    if (line.timedwords) {
      let lasttime = minwordms;
      for (let j = 0; j < line.timedwords.length; j += 1) {
        let wt = line.timedwords[j].timems;
        if (hasnext && wt > nextms) {
          wt = nextms;
        }
        if (wt < lasttime) {
          wt = lasttime;
        }
        current.words.push({ text: line.timedwords[j].text, timems: wt });
        lasttime = wt;
      }

      const lastword = current.words[current.words.length - 1];
      if (line.endtimems > line.timedwords[line.timedwords.length - 1].timems) {
        vocalendms = hasnext ? Math.min(nextms, Math.max(lasttime, line.endtimems)) : Math.max(lasttime, line.endtimems);
      } else {
        const tail = lastword.timems + getwordweight(lastword.text) * 280;
        vocalendms = hasnext ? Math.min(nextms, tail) : tail;
      }
    } else {
      const hasbreakstamp = line.endtimems > line.timems;
      const linespan = hasbreakstamp ? Math.min(rawspan, line.endtimems - line.timems) : rawspan;
      const estimated = estimatelinewords(words, line.timems, linespan);
      let lasttime = minwordms;
      for (let j = 0; j < estimated.timedwords.length; j += 1) {
        const wt = Math.max(lasttime, estimated.timedwords[j].timems);
        current.words.push({ text: estimated.timedwords[j].text, timems: wt });
        lasttime = wt;
      }
      vocalendms = hasbreakstamp
        ? Math.min(nextms, Math.max(lasttime, line.endtimems))
        : Math.max(lasttime, estimated.vocalendms);
    }

    if (current.linecount === 0) {
      current.startms = current.words[0].timems;
    }

    const holdms = !line.timedwords && line.endtimems > line.timems ? 0 : 900;
    const lineend = hasnext ? Math.min(nextms, vocalendms + holdms) : vocalendms + holdms;
    current.endms = Math.max(current.endms, lineend);
    current.lines.push({
      text: line.text,
      startms: current.words[current.words.length - words.length].timems,
      vocalendms: vocalendms,
      nextms: nextms,
    });
    current.linecount += 1;
    current.charcount += linecharcount;
    prevvocalendms = vocalendms;
  }

  const output = [];
  for (let i = 0; i < paragraphs.length; i += 1) {
    let endms = paragraphs[i].endms;
    if (i + 1 < paragraphs.length) {
      endms = Math.min(endms, paragraphs[i + 1].startms);
    }
    output.push({
      startms: paragraphs[i].startms,
      endms: Math.max(paragraphs[i].startms, endms),
      blankbefore: paragraphs[i].blankbefore,
      words: paragraphs[i].words,
      lines: paragraphs[i].lines,
    });
  }
  return mergeorphanparagraphs(output);
}

// attach 1-word orphan paragraphs (e.g. "Wait", "Haha", "Again") to the closer neighbor when no real break separates them
function mergeorphanparagraphs(paragraphs) {
  const maxgapms = 2500;
  const merged = [];
  for (let i = 0; i < paragraphs.length; i += 1) {
    const p = paragraphs[i];
    if (p.words.length === 1) {
      const prev = merged.length > 0 ? merged[merged.length - 1] : null;
      const next = i + 1 < paragraphs.length ? paragraphs[i + 1] : null;
      const prevgap = prev && !p.blankbefore ? p.startms - prev.endms : Infinity;
      const nextgap = next && !next.blankbefore ? next.startms - p.endms : Infinity;
      const canprev = prevgap < maxgapms;
      const cannext = nextgap < maxgapms;

      if (canprev && (!cannext || prevgap <= nextgap)) {
        prev.endms = Math.max(prev.endms, p.endms);
        prev.words.push(...p.words);
        prev.lines.push(...p.lines);
        continue;
      }
      if (cannext) {
        next.startms = Math.min(next.startms, p.startms);
        next.endms = Math.max(next.endms, p.endms);
        next.blankbefore = p.blankbefore;
        next.words.unshift(...p.words);
        next.lines.unshift(...p.lines);
        continue;
      }
    }
    merged.push(p);
  }
  return merged.map((p) => ({
    startms: p.startms,
    endms: p.endms,
    words: p.words,
    lines: p.lines,
  }));
}

function makeunsyncedparagraph(wordlist) {
  const words = [];
  for (let i = 0; i < wordlist.length; i += 1) {
    words.push({ text: wordlist[i], timems: 0 });
  }
  return { startms: 0, endms: 0, words: words };
}

function buildunsyncedparagraphs(lines) {
  const paragraphs = [];
  let words = [];
  let charcount = 0;
  let linecount = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const linewords = splitintowords(lines[i].text);
    if (linewords.length === 0) continue;

    const linecharcount = visualcharcount(lines[i].text);
    const toobig =
      lines[i].blankbefore ||
      linecount >= 3 ||
      words.length + linewords.length > 18 ||
      charcount + linecharcount > 44;
    // keep 1-word continuation lines attached instead of stranding them alone
    if (words.length > 0 && toobig && (lines[i].blankbefore || linewords.length > 1)) {
      paragraphs.push(makeunsyncedparagraph(words));
      words = [];
      charcount = 0;
      linecount = 0;
    }

    for (let j = 0; j < linewords.length; j += 1) {
      words.push(linewords[j]);
    }
    charcount += linecharcount;
    linecount += 1;
  }

  if (words.length > 0) {
    paragraphs.push(makeunsyncedparagraph(words));
  }
  return paragraphs;
}

export function packagelyrics(source, parsed, durationms) {
  if (!parsed || parsed.lines.length === 0) {
    return null;
  }

  // downgrade single-line stamped lyrics consistently across sidecar, embedded, and lrclib
  const trustedsynced = istrustedsynced(parsed);
  let paragraphs;
  if (trustedsynced) {
    paragraphs = buildsyncedparagraphs(parsed.lines, Number(durationms) || 0);
  } else {
    paragraphs = buildunsyncedparagraphs(parsed.lines);
  }

  let timedlinecount = 0;
  let wholeseccount = 0;
  if (trustedsynced) {
    for (let i = 0; i < parsed.lines.length; i += 1) {
      if (parsed.lines[i].timedwords) {
        timedlinecount += 1;
      }
      if (parsed.lines[i].timems % 1000 === 0) {
        wholeseccount += 1;
      }
    }
  }

  const wordsynced = trustedsynced && timedlinecount * 2 >= parsed.lines.length;
  const coarsesynced =
    trustedsynced &&
    !wordsynced &&
    parsed.lines.length >= 4 &&
    wholeseccount * 10 >= parsed.lines.length * 6;

  return {
    status: 'ready',
    source: source,
    synced: trustedsynced,
    wordsynced: wordsynced,
    coarsesynced: coarsesynced,
    paragraphs: paragraphs,
  };
}
