const BREATH_PUNCTUATION = ['~', '...', ',', ';', ':', '—', '–', '-'];
const CJK_CHAR_REGEX = /[\u3040-\u30ff\u4e00-\u9fff\uac00-\ud7af]/g;
const VOWEL_GROUP_REGEX = /[aeiouy]+/gi;
const REPEATED_LETTER_REGEX = /([a-z])\1{3,}/gi;

// Rough spoken syllable count (works for English, Korean, Japanese, and Chinese)
function countSyllables(word) {
  const cjkMatches = word.match(CJK_CHAR_REGEX);
  if (cjkMatches && cjkMatches.length > 0) {
    return cjkMatches.length;
  }

  const lettersOnly = word.toLowerCase().replace(/[^a-z]/g, '');
  if (!lettersOnly) {
    return 1;
  }

  const vowelGroups = lettersOnly.match(VOWEL_GROUP_REGEX);
  let count = vowelGroups ? vowelGroups.length : 1;

  // Subtract silent trailing "e" (like "like", "time"), except words ending in "le"
  if (lettersOnly.length >= 4 && lettersOnly.endsWith('e') && !lettersOnly.endsWith('le')) {
    if (count > 1) {
      count -= 1;
    }
  }

  // Give extra hold time for stretched vowels like "iiiiiiiii~"
  const repeats = lettersOnly.match(REPEATED_LETTER_REGEX);
  if (repeats) {
    for (let i = 0; i < repeats.length; i += 1) {
      count += Math.floor((repeats[i].length - 2) / 2);
    }
  }

  return Math.max(1, count);
}

function getWordWeight(word) {
  let weight = countSyllables(word);
  for (let i = 0; i < BREATH_PUNCTUATION.length; i += 1) {
    if (word.endsWith(BREATH_PUNCTUATION[i])) {
      weight += 1;
      break;
    }
  }
  return weight;
}

function splitIntoWords(text) {
  const parts = text.split(/\s+/);
  const words = [];
  for (let i = 0; i < parts.length; i += 1) {
    if (parts[i]) {
      words.push(parts[i]);
    }
  }
  return words;
}

function shouldStartNewParagraph(current, line, prevLine, newWordCount) {
  if (!current) return true;
  if (line.blankBefore) return true;
  if (prevLine && line.timeMs - prevLine.timeMs >= 8000) return true;
  if (current.lineCount >= 3) return true;
  if (current.words.length + newWordCount > 18) return true;
  if (current.charCount + line.text.length > 44) return true;
  return false;
}

function estimateLineWords(words, lineTimeMs, rawSpan) {
  let totalWeight = 0;
  let totalSyllables = 0;
  const weights = [];
  for (let i = 0; i < words.length; i += 1) {
    totalSyllables += countSyllables(words[i]);
    const w = getWordWeight(words[i]);
    weights.push(w);
    totalWeight += w;
  }

  // Dense fast lines use almost the full gap; sparse slow lines follow natural syllable pace
  const usableSpan = Math.max(250, rawSpan - 120);
  const desiredSpan = Math.max(totalSyllables * 380, Math.round(rawSpan * 0.45));
  const revealSpan = Math.min(usableSpan, desiredSpan);

  const result = [];
  let weightSoFar = 0;
  for (let i = 0; i < words.length; i += 1) {
    const offset = (weightSoFar / totalWeight) * revealSpan;
    result.push({
      text: words[i],
      timeMs: Math.round(lineTimeMs + offset),
    });
    weightSoFar += weights[i];
  }

  return {
    timedWords: result,
    vocalEndMs: lineTimeMs + revealSpan,
  };
}

function buildSyncedParagraphs(lines) {
  const paragraphs = [];
  let current = null;
  let prevLine = null;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    const words = splitIntoWords(line.text);
    if (words.length === 0) continue;

    if (shouldStartNewParagraph(current, line, prevLine, words.length)) {
      current = {
        startMs: line.timeMs,
        endMs: line.timeMs,
        lineCount: 0,
        charCount: 0,
        words: [],
      };
      paragraphs.push(current);
    }

    let rawSpan = 4000;
    if (i + 1 < lines.length) {
      rawSpan = Math.max(400, lines[i + 1].timeMs - line.timeMs);
    }

    let vocalEndMs = line.timeMs;
    if (line.timedWords) {
      for (let j = 0; j < line.timedWords.length; j += 1) {
        current.words.push(line.timedWords[j]);
      }
      const lastWord = line.timedWords[line.timedWords.length - 1];
      vocalEndMs = Math.max(line.timeMs, line.endTimeMs || lastWord.timeMs);
    } else {
      const estimated = estimateLineWords(words, line.timeMs, rawSpan);
      for (let j = 0; j < estimated.timedWords.length; j += 1) {
        current.words.push(estimated.timedWords[j]);
      }
      vocalEndMs = estimated.vocalEndMs;
    }

    // Hold the finished paragraph for 2.5s before treating the gap as instrumental
    current.endMs = Math.min(line.timeMs + rawSpan, vocalEndMs + 2500);
    current.lineCount += 1;
    current.charCount += line.text.length;
    prevLine = line;
  }

  const output = [];
  for (let i = 0; i < paragraphs.length; i += 1) {
    output.push({
      startMs: paragraphs[i].startMs,
      endMs: paragraphs[i].endMs,
      words: paragraphs[i].words,
    });
  }
  return output;
}

function makeUnsyncedParagraph(wordList) {
  const words = [];
  for (let i = 0; i < wordList.length; i += 1) {
    words.push({ text: wordList[i], timeMs: 0 });
  }
  return { startMs: 0, endMs: 0, words: words };
}

function buildUnsyncedParagraphs(lines) {
  const paragraphs = [];
  let words = [];
  let charCount = 0;
  let lineCount = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const lineWords = splitIntoWords(lines[i].text);
    if (lineWords.length === 0) continue;

    const tooBig =
      lineCount >= 3 || words.length + lineWords.length > 18 || charCount + lines[i].text.length > 44;
    if (words.length > 0 && tooBig) {
      paragraphs.push(makeUnsyncedParagraph(words));
      words = [];
      charCount = 0;
      lineCount = 0;
    }

    for (let j = 0; j < lineWords.length; j += 1) {
      words.push(lineWords[j]);
    }
    charCount += lines[i].text.length;
    lineCount += 1;
  }

  if (words.length > 0) {
    paragraphs.push(makeUnsyncedParagraph(words));
  }
  return paragraphs;
}

export function packageLyrics(source, parsed) {
  if (!parsed || parsed.lines.length === 0) {
    return null;
  }

  let paragraphs;
  if (parsed.synced) {
    paragraphs = buildSyncedParagraphs(parsed.lines);
  } else {
    paragraphs = buildUnsyncedParagraphs(parsed.lines);
  }

  let hasWordTiming = false;
  if (parsed.synced) {
    for (let i = 0; i < parsed.lines.length; i += 1) {
      if (parsed.lines[i].timedWords) {
        hasWordTiming = true;
        break;
      }
    }
  }

  return {
    status: 'ready',
    source: source,
    synced: parsed.synced,
    wordSynced: hasWordTiming,
    paragraphs: paragraphs,
  };
}
