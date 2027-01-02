import { getwordweight } from './paragraphs.mjs';
import { compactcjkspaces, createtimeoutsignal, parseretryafterms, retrycooldownms } from './shared.mjs';

const translatetarget = 'https://translate.googleapis.com/translate_a/single';
const mymemorybase = 'https://api.mymemory.translated.net/get';
const kanjiapibase = 'https://kanjiapi.dev/v1/kanji/';
const mymemorymaxbytes = 420;
const providercooldownms = 10 * 60 * 1000;
const kanjiconcurrency = 6;
const batchconcurrency = 2;
const batchlines = 20;
const batchchars = 1500;
const singleconcurrency = 4;
const maxparalines = 3;
const maxparawords = 12;
const maxparachars = 44;
const requesttimeoutms = 5000;

const kanjiregex = /[\u3400-\u9fff]/;
const kanaregex = /[\u3040-\u30ff\uff65-\uff9f]/;
const hangulregex = /[\u1100-\u11ff\u3130-\u318f\uac00-\ud7af]/;

const englishwords = new Set([
  'the', 'you', "you're", "you'd", "you'll", "you've", "i'm", "i'll", "i've", "i'd",
  "it's", "that's", "don't", "won't", "can't", "didn't", "couldn't", "wouldn't",
  'your', 'my', 'our', 'their', 'with', 'from', 'that', 'this', 'what', 'when',
  'where', 'have', 'just', 'never', 'always', 'every', 'everything', 'nothing',
  'something', 'all', 'and', 'but', 'for', 'are', 'was', 'were', 'been', 'will',
  'would', 'could', 'should', 'there', 'here', 'love', 'know', 'want', 'need',
  'feel', 'tell', 'come', 'back', 'like', 'away', 'yeah', 'baby', 'myself',
]);

const hangulinitials = [
  'g', 'kk', 'n', 'd', 'tt', 'r', 'm', 'b', 'pp', 's',
  'ss', '', 'j', 'jj', 'ch', 'k', 't', 'p', 'h',
];
const hangulvowels = [
  'a', 'ae', 'ya', 'yae', 'eo', 'e', 'yeo', 'ye', 'o', 'wa',
  'wae', 'oe', 'yo', 'u', 'wo', 'we', 'wi', 'yu', 'eu', 'ui', 'i',
];
const hangulfinals = [
  '', 'k', 'k', 'k', 'n', 'n', 'n', 't', 'l', 'k', 'm', 'p', 'l', 'l',
  'p', 'l', 'm', 'p', 'p', 't', 't', 'ng', 't', 't', 'k', 't', 'p', 'h',
];
const hanguljamomap = {
  ㄱ: 'g', ㄲ: 'kk', ㄴ: 'n', ㄷ: 'd', ㄸ: 'tt', ㄹ: 'r', ㅁ: 'm',
  ㅂ: 'b', ㅃ: 'pp', ㅅ: 's', ㅆ: 'ss', ㅇ: '', ㅈ: 'j', ㅉ: 'jj',
  ㅊ: 'ch', ㅋ: 'k', ㅌ: 't', ㅍ: 'p', ㅎ: 'h',
  ㅏ: 'a', ㅐ: 'ae', ㅑ: 'ya', ㅒ: 'yae', ㅓ: 'eo', ㅔ: 'e', ㅕ: 'yeo',
  ㅖ: 'ye', ㅗ: 'o', ㅘ: 'wa', ㅙ: 'wae', ㅚ: 'oe', ㅛ: 'yo', ㅜ: 'u',
  ㅝ: 'wo', ㅞ: 'we', ㅟ: 'wi', ㅠ: 'yu', ㅡ: 'eu', ㅢ: 'ui', ㅣ: 'i',
};

const kanadigraphs = {
  きゃ: 'kya', きゅ: 'kyu', きょ: 'kyo',
  しゃ: 'sha', しゅ: 'shu', しょ: 'sho',
  ちゃ: 'cha', ちゅ: 'chu', ちょ: 'cho',
  にゃ: 'nya', にゅ: 'nyu', にょ: 'nyo',
  ひゃ: 'hya', ひゅ: 'hyu', ひょ: 'hyo',
  みゃ: 'mya', みゅ: 'myu', みょ: 'myo',
  りゃ: 'rya', りゅ: 'ryu', りょ: 'ryo',
  ぎゃ: 'gya', ぎゅ: 'gyu', ぎょ: 'gyo',
  じゃ: 'ja', じゅ: 'ju', じょ: 'jo',
  ぢゃ: 'ja', ぢゅ: 'ju', ぢょ: 'jo',
  びゃ: 'bya', びゅ: 'byu', びょ: 'byo',
  ぴゃ: 'pya', ぴゅ: 'pyu', ぴょ: 'pyo',
  ふぁ: 'fa', ふぃ: 'fi', ふぇ: 'fe', ふぉ: 'fo',
  ゔぁ: 'va', ゔぃ: 'vi', ゔぇ: 've', ゔぉ: 'vo',
  しぇ: 'she', じぇ: 'je', ぢぇ: 'je', ちぇ: 'che',
  つぁ: 'tsa', つぃ: 'tsi', つぇ: 'tse', つぉ: 'tso',
  くぁ: 'kwa', くぃ: 'kwi', くぇ: 'kwe', くぉ: 'kwo',
  てぃ: 'ti', でぃ: 'di', うぃ: 'wi', うぇ: 'we', うぉ: 'wo',
};

const kanasingles = {
  あ: 'a', い: 'i', う: 'u', え: 'e', お: 'o',
  か: 'ka', き: 'ki', く: 'ku', け: 'ke', こ: 'ko',
  さ: 'sa', し: 'shi', す: 'su', せ: 'se', そ: 'so',
  た: 'ta', ち: 'chi', つ: 'tsu', て: 'te', と: 'to',
  な: 'na', に: 'ni', ぬ: 'nu', ね: 'ne', の: 'no',
  は: 'ha', ひ: 'hi', ふ: 'fu', へ: 'he', ほ: 'ho',
  ま: 'ma', み: 'mi', む: 'mu', め: 'me', も: 'mo',
  や: 'ya', ゆ: 'yu', よ: 'yo',
  ら: 'ra', り: 'ri', る: 'ru', れ: 're', ろ: 'ro',
  わ: 'wa', ゐ: 'wi', ゑ: 'we', を: 'wo', ん: 'n',
  が: 'ga', ぎ: 'gi', ぐ: 'gu', げ: 'ge', ご: 'go',
  ざ: 'za', じ: 'ji', ず: 'zu', ぜ: 'ze', ぞ: 'zo',
  だ: 'da', ぢ: 'ji', づ: 'zu', で: 'de', ど: 'do',
  ば: 'ba', び: 'bi', ぶ: 'bu', べ: 'be', ぼ: 'bo',
  ぱ: 'pa', ぴ: 'pi', ぷ: 'pu', ぺ: 'pe', ぽ: 'po',
  ぁ: 'a', ぃ: 'i', ぅ: 'u', ぇ: 'e', ぉ: 'o',
  ゃ: 'ya', ゅ: 'yu', ょ: 'yo', ゔ: 'vu',
};

const cyrillicmap = {
  а: 'a', б: 'b', в: 'v', г: 'g', д: 'd', е: 'e', ё: 'yo', ж: 'zh', з: 'z',
  и: 'i', й: 'y', к: 'k', л: 'l', м: 'm', н: 'n', о: 'o', п: 'p', р: 'r',
  с: 's', т: 't', у: 'u', ф: 'f', х: 'kh', ц: 'ts', ч: 'ch', ш: 'sh',
  щ: 'shch', ъ: '', ы: 'y', ь: '', э: 'e', ю: 'yu', я: 'ya',
};

// hold modes only for the single currently playing track+source (no multi-song or disk cache)
let activetrackkey = null;
let activesource = null;
let modeslots = Object.create(null);
let googleblockeduntil = 0;
let mymemoryblockeduntil = 0;
let kanjiapiblockeduntil = 0;

function resetfortrack(trackkey, lyrics) {
  const keys = Object.keys(modeslots);
  for (let i = 0; i < keys.length; i += 1) {
    const slot = modeslots[keys[i]];
    if (slot.controller) {
      slot.controller.abort();
    }
  }
  activetrackkey = trackkey;
  activesource = lyrics;
  modeslots = Object.create(null);
}

function getslot(mode) {
  if (!Object.hasOwn(modeslots, mode)) {
    modeslots[mode] = {
      result: null,
      loading: false,
      controller: null,
      failuntil: 0,
      failquota: false,
      requestid: 0,
    };
  }
  return modeslots[mode];
}

function tohiragana(ch) {
  const code = ch.charCodeAt(0);
  if (code >= 0x30a1 && code <= 0x30f6) {
    return String.fromCharCode(code - 0x60);
  }
  return ch;
}

function romanizehangulchar(ch) {
  const code = ch.charCodeAt(0);
  if (code < 0xac00 || code > 0xd7a3) return null;
  const sindex = code - 0xac00;
  const cho = Math.floor(sindex / 588);
  const jung = Math.floor((sindex % 588) / 28);
  const jong = sindex % 28;
  return hangulinitials[cho] + hangulvowels[jung] + hangulfinals[jong];
}

function safechar(codepoint, fallback) {
  return Number.isFinite(codepoint) && codepoint >= 0 && codepoint <= 0x10ffff
    ? String.fromCodePoint(codepoint)
    : fallback;
}

function decodeentities(text) {
  return String(text || '')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&#39;|&apos;/g, "'")
    .replace(/&#x([0-9a-fA-F]+);/g, (m, hex) => safechar(parseInt(hex, 16), m))
    .replace(/&#(\d+);/g, (m, dec) => safechar(parseInt(dec, 10), m));
}

export function romanizetext(text) {
  // normalize only halfwidth katakana (ｱｲｳ -> アイウ) so hangul compatibility jamo (ㅋ, ㅠ) stay intact
  const input = String(text || '').replace(/[\uff65-\uff9f]+/g, (m) => m.normalize('NFKC'));
  let out = '';
  let doublenext = false;

  for (let i = 0; i < input.length; i += 1) {
    const ch = input[i];
    const hangul = romanizehangulchar(ch);
    if (hangul !== null) {
      out += hangul;
      doublenext = false;
      continue;
    }

    if (Object.hasOwn(hanguljamomap, ch)) {
      out += hanguljamomap[ch];
      doublenext = false;
      continue;
    }

    const hira = tohiragana(ch);
    if (hira === 'っ') {
      if (
        i + 1 < input.length &&
        tohiragana(input[i + 1]) !== 'っ' &&
        (kanaregex.test(input[i + 1]) || kanjiregex.test(input[i + 1]))
      ) {
        doublenext = true;
      }
      continue;
    }
    if (hira === 'ー') {
      const prev = out[out.length - 1];
      if (prev && 'aeiou'.includes(prev)) {
        out += prev;
      } else {
        out += '-';
      }
      continue;
    }

    let piece = null;
    if (i + 1 < input.length) {
      const pair = hira + tohiragana(input[i + 1]);
      if (Object.hasOwn(kanadigraphs, pair)) {
        piece = kanadigraphs[pair];
        i += 1;
      }
    }
    if (piece === null && Object.hasOwn(kanasingles, hira)) {
      piece = kanasingles[hira];
    }
    if (piece !== null) {
      if (doublenext && piece.length > 0 && !'aeiou'.includes(piece[0])) {
        out += piece[0] === 'c' ? 't' : piece[0];
      }
      out += piece;
      doublenext = false;
      continue;
    }

    const lower = ch.toLowerCase();
    if (Object.hasOwn(cyrillicmap, lower)) {
      out += cyrillicmap[lower];
      doublenext = false;
      continue;
    }

    out += ch;
    doublenext = false;
  }

  return out;
}

function islikelyenglish(text) {
  const words = String(text || '')
    .toLowerCase()
    .replace(/[^\p{L}'\s]/gu, ' ')
    .split(/\s+/)
    .filter(Boolean);
  if (words.length === 0) return true;
  let hits = 0;
  for (let i = 0; i < words.length; i += 1) {
    if (englishwords.has(words[i])) hits += 1;
  }
  return hits >= 2 || (words.length <= 2 && hits === 1);
}

function countmatches(text, regex) {
  let count = 0;
  for (let i = 0; i < text.length; i += 1) {
    if (regex.test(text[i])) count += 1;
  }
  return count;
}

export function detectlanguage(text) {
  const input = String(text || '');
  const hangulcount = countmatches(input, hangulregex);
  const kanacount = countmatches(input, kanaregex);
  if (hangulcount > 0 && hangulcount >= kanacount) return 'ko';
  if (kanacount > 0) return 'ja';
  if (kanjiregex.test(input)) return 'zh-CN';
  if (/[\u0400-\u04ff]/.test(input)) return 'ru';
  if (/[\u0370-\u03ff]/.test(input)) return 'el';
  if (/[\u0600-\u06ff]/.test(input)) return 'ar';
  if (/[\u0e00-\u0e7f]/.test(input)) return 'th';
  if (/[\u0900-\u097f]/.test(input)) return 'hi';
  return null;
}

// require kana ratio before calling a kanji-heavy song japanese (avoids stray kana flipping chinese)
function detectsonglanguage(paragraphs) {
  let kanacount = 0;
  let hangulcount = 0;
  let kanjicount = 0;
  for (let i = 0; i < paragraphs.length; i += 1) {
    const line = paragraphs[i].words.map((w) => w.text).join(' ');
    kanacount += countmatches(line, kanaregex);
    hangulcount += countmatches(line, hangulregex);
    kanjicount += countmatches(line, kanjiregex);
  }
  if (kanacount > 0 && kanacount >= hangulcount && (kanjicount === 0 || kanacount * 10 >= kanjicount)) {
    return 'ja';
  }
  if (hangulcount > 0 && hangulcount > kanacount) return 'ko';
  if (kanjicount > 0) return 'zh-CN';
  return null;
}

function detectlinelang(text, songlang) {
  const hangulcount = countmatches(text, hangulregex);
  const kanacount = countmatches(text, kanaregex);
  if (hangulcount > 0 && hangulcount >= kanacount) return 'ko';
  if (kanacount > 0) return 'ja';
  if (kanjiregex.test(text)) return songlang === 'ja' ? 'ja' : 'zh-CN';
  return detectlanguage(text);
}

function pickseparator(texts) {
  const candidates = ['◆', '¤', '§'];
  for (let i = 0; i < candidates.length; i += 1) {
    const sep = candidates[i];
    let used = false;
    for (let j = 0; j < texts.length; j += 1) {
      if (texts[j].includes(sep)) {
        used = true;
        break;
      }
    }
    if (!used) return sep;
  }
  return null;
}

function splitintobatches(items) {
  const batches = [];
  let current = [];
  let chars = 0;

  for (let i = 0; i < items.length; i += 1) {
    const item = items[i];
    const nextchars = chars + item.text.length + 3;
    if (current.length > 0 && (current.length >= batchlines || nextchars > batchchars)) {
      batches.push(current);
      current = [];
      chars = 0;
    }
    current.push(item);
    chars += item.text.length + 3;
  }

  if (current.length > 0) {
    batches.push(current);
  }
  return batches;
}

async function fetchgoogle(querytext, sourcelang, needromaji, signal) {
  if (Date.now() < googleblockeduntil) {
    return { ok: false, ratelimited: true, translated: '', romaji: '' };
  }
  const dt = needromaji ? '&dt=t&dt=rm' : '&dt=t';
  const url = `${translatetarget}?client=gtx&sl=${encodeURIComponent(sourcelang)}&tl=en${dt}`;
  const merged = createtimeoutsignal(requesttimeoutms, signal);
  try {
    const res = await fetch(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/x-www-form-urlencoded;charset=UTF-8' },
      body: new URLSearchParams({ q: querytext }),
      signal: merged.signal,
    });

    if (!res.ok) {
      const blocked = res.status === 429 || res.status === 403 || res.status === 503;
      if (blocked) {
        googleblockeduntil = Date.now() + parseretryafterms(res.headers.get('retry-after'), providercooldownms);
      }
      return { ok: false, ratelimited: blocked, translated: '', romaji: '' };
    }

    let data;
    try {
      data = await res.json();
    } catch {
      // non-json response (e.g. html captcha/interstitial) triggers cooldown
      googleblockeduntil = Date.now() + providercooldownms;
      return { ok: false, ratelimited: true, translated: '', romaji: '' };
    }

    if (!Array.isArray(data) || !Array.isArray(data[0])) {
      return { ok: false, ratelimited: false, translated: '', romaji: '' };
    }

    let translated = '';
    let romaji = '';
    for (let i = 0; i < data[0].length; i += 1) {
      const row = data[0][i];
      if (!Array.isArray(row)) continue;
      if (typeof row[0] === 'string') {
        translated += row[0];
      } else if (row[0] === null && typeof row[3] === 'string') {
        romaji += row[3];
      }
    }

    return { ok: true, ratelimited: false, translated: translated, romaji: romaji };
  } finally {
    merged.cleanup();
  }
}

async function fetchmymemory(querytext, sourcelang, signal) {
  if (Date.now() < mymemoryblockeduntil) {
    return { ok: false, ratelimited: true, translated: '' };
  }
  const pairlang = sourcelang === 'auto' ? 'autodetect' : sourcelang;
  const url = `${mymemorybase}?q=${encodeURIComponent(querytext)}&langpair=${encodeURIComponent(pairlang)}|en`;
  const merged = createtimeoutsignal(requesttimeoutms, signal);
  try {
    const res = await fetch(url, { signal: merged.signal });
    if (!res.ok) {
      if (res.status === 429) {
        mymemoryblockeduntil = Date.now() + parseretryafterms(res.headers.get('retry-after'), providercooldownms);
      }
      return { ok: false, ratelimited: res.status === 429, translated: '' };
    }
    const data = await res.json();
    if (data && (data.quotaFinished || data.responseStatus === 429)) {
      mymemoryblockeduntil = Date.now() + providercooldownms;
      return { ok: false, ratelimited: true, translated: '' };
    }
    // mymemory returns 403 specifically when autodetect sees english ("two distinct languages")
    const details = String((data && data.responseDetails) || '').toLowerCase();
    if (sourcelang === 'auto' && data && data.responseStatus === 403 && details.includes('distinct')) {
      return { ok: true, ratelimited: false, translated: querytext };
    }
    const translated = data && data.responseData && data.responseData.translatedText;
    if (data && data.responseStatus === 200 && typeof translated === 'string' && translated.trim()) {
      return { ok: true, ratelimited: false, translated: decodeentities(translated.trim()) };
    }
    return { ok: false, ratelimited: false, translated: '' };
  } finally {
    merged.cleanup();
  }
}

function splitmymemorychunks(texts) {
  const chunks = [];
  let current = [];
  let bytes = 0;
  for (let i = 0; i < texts.length; i += 1) {
    const linebytes = Buffer.byteLength(texts[i], 'utf8') + 1;
    if (current.length > 0 && bytes + linebytes > mymemorymaxbytes) {
      chunks.push(current);
      current = [];
      bytes = 0;
    }
    current.push({ index: i, text: texts[i] });
    bytes += linebytes;
  }
  if (current.length > 0) chunks.push(current);
  return chunks;
}

async function fetchmymemorybatch(texts, sourcelang, signal) {
  if (Date.now() < mymemoryblockeduntil) {
    return { ok: false, ratelimited: true, translations: null, romajis: null };
  }
  const chunks = splitmymemorychunks(texts);
  const translations = texts.slice();
  let ratelimited = false;
  let anyfailed = false;

  for (let c = 0; c < chunks.length; c += batchconcurrency) {
    if ((signal && signal.aborted) || ratelimited) {
      if (ratelimited) anyfailed = true;
      break;
    }
    const end = Math.min(c + batchconcurrency, chunks.length);
    const jobs = [];
    for (let k = c; k < end; k += 1) {
      const chunk = chunks[k];
      jobs.push(
        (async () => {
          if (ratelimited || Date.now() < mymemoryblockeduntil) {
            ratelimited = true;
            anyfailed = true;
            return;
          }
          const joined = chunk.map((item) => item.text).join('\n');
          const res = await fetchmymemory(joined, sourcelang, signal);
          if (res.ratelimited) {
            ratelimited = true;
            anyfailed = true;
            return;
          }
          if (res.ok) {
            const parts = res.translated.split('\n').map((s) => s.trim());
            if (parts.length === chunk.length && parts.every(Boolean)) {
              for (let p = 0; p < chunk.length; p += 1) {
                translations[chunk[p].index] = parts[p];
              }
              return;
            }
          }
          // fallback: translate mismatched chunk line-by-line (skip if rate-limited)
          for (let p = 0; p < chunk.length; p += 1) {
            if (signal && signal.aborted) return;
            if (ratelimited || Date.now() < mymemoryblockeduntil) {
              ratelimited = true;
              anyfailed = true;
              return;
            }
            const one = await fetchmymemory(chunk[p].text, sourcelang, signal);
            if (one.ratelimited) {
              ratelimited = true;
              anyfailed = true;
              return;
            }
            if (one.ok) {
              translations[chunk[p].index] = one.translated;
            } else {
              anyfailed = true;
            }
          }
        })(),
      );
    }
    await Promise.all(jobs);
  }

  return {
    ok: !anyfailed,
    ratelimited: ratelimited,
    translations: translations,
    romajis: [],
  };
}

async function fetchgooglebatch(texts, sourcelang, needromaji, signal) {
  if (Date.now() < googleblockeduntil) {
    return { ok: false, ratelimited: true, translations: null, romajis: null };
  }

  if (texts.length === 1) {
    const one = await fetchgoogle(texts[0], sourcelang, needromaji, signal);
    if (!one.ok) {
      return { ok: false, ratelimited: one.ratelimited, translations: null, romajis: null };
    }
    const tr = one.translated.trim();
    const rm = one.romaji.trim().toLowerCase();
    if ((!needromaji && !tr) || (needromaji && !rm)) {
      return { ok: false, ratelimited: false, translations: null, romajis: null };
    }
    return {
      ok: true,
      ratelimited: false,
      translations: [tr || texts[0]],
      romajis: [rm || romanizetext(texts[0])],
    };
  }

  const sep = pickseparator(texts);
  if (sep !== null) {
    const res = await fetchgoogle(texts.join(`\n${sep}\n`), sourcelang, needromaji, signal);
    if (!res.ok) {
      return { ok: false, ratelimited: res.ratelimited, translations: null, romajis: null };
    }

    const translations = res.translated.split(sep).map((s) => s.trim());
    const romajis = needromaji ? res.romaji.split(sep).map((s) => s.trim().toLowerCase()) : [];

    const enmatches = translations.length === texts.length && translations.every(Boolean);
    const rmmatches = !needromaji || (romajis.length === texts.length && romajis.every(Boolean));
    if (enmatches && rmmatches) {
      return { ok: true, ratelimited: false, translations: translations, romajis: romajis };
    }
  }

  // fallback: query individual lines with bounded concurrency (stop immediately on 429)
  let ratelimited = false;
  let anyfailed = false;
  const translations = new Array(texts.length);
  const romajis = new Array(texts.length);

  for (let i = 0; i < texts.length; i += singleconcurrency) {
    if ((signal && signal.aborted) || ratelimited || Date.now() < googleblockeduntil) {
      if (ratelimited || Date.now() < googleblockeduntil) {
        return { ok: false, ratelimited: true, translations: null, romajis: null };
      }
      return { ok: false, ratelimited: false, translations: null, romajis: null };
    }
    const end = Math.min(i + singleconcurrency, texts.length);
    const jobs = [];
    for (let j = i; j < end; j += 1) {
      const line = texts[j];
      jobs.push(
        fetchgoogle(line, sourcelang, needromaji, signal).then((one) => {
          if (one.ratelimited) ratelimited = true;
          const tr = one.translated.trim();
          const rm = one.romaji.trim().toLowerCase();
          if (one.ok && (needromaji ? rm : tr)) {
            translations[j] = tr || line;
            romajis[j] = rm || romanizetext(line);
          } else {
            anyfailed = true;
            translations[j] = line;
            romajis[j] = romanizetext(line);
          }
        }),
      );
    }
    await Promise.all(jobs);
  }

  return {
    ok: !anyfailed,
    ratelimited: ratelimited,
    translations: translations,
    romajis: romajis,
  };
}

function cleanstem(reading) {
  const trimmed = String(reading || '').replace(/^-|-$/g, '');
  const dot = trimmed.indexOf('.');
  return dot >= 0 ? trimmed.slice(0, dot) : trimmed;
}

function pickkanjireading(entry, iscompound) {
  const onlist = Array.isArray(entry.on_readings) ? entry.on_readings : [];
  const kunlist = Array.isArray(entry.kun_readings) ? entry.kun_readings : [];
  if (iscompound && onlist.length > 0) {
    return cleanstem(onlist[0]);
  }
  if (kunlist.length > 0) {
    for (let i = 0; i < kunlist.length; i += 1) {
      if (!kunlist[i].startsWith('-')) {
        return cleanstem(kunlist[i]);
      }
    }
    return cleanstem(kunlist[0]);
  }
  if (onlist.length > 0) {
    return cleanstem(onlist[0]);
  }
  return '';
}

async function fetchkanjiapibatch(texts, signal) {
  if (Date.now() < kanjiapiblockeduntil) {
    return { ok: false, ratelimited: true, translations: null, romajis: null };
  }

  const unique = [];
  const seen = Object.create(null);
  for (let i = 0; i < texts.length; i += 1) {
    const line = texts[i];
    for (let j = 0; j < line.length; j += 1) {
      const ch = line[j];
      if (kanjiregex.test(ch) && !seen[ch]) {
        seen[ch] = true;
        unique.push(ch);
      }
    }
  }

  // local per-request map only (not stored across songs or polls)
  const kanjimap = Object.create(null);
  let ratelimited = false;
  let serverfailed = false;

  for (let i = 0; i < unique.length; i += kanjiconcurrency) {
    if ((signal && signal.aborted) || ratelimited || serverfailed) {
      break;
    }
    const end = Math.min(i + kanjiconcurrency, unique.length);
    const jobs = [];
    for (let j = i; j < end; j += 1) {
      const ch = unique[j];
      const merged = createtimeoutsignal(requesttimeoutms, signal);
      jobs.push(
        fetch(`${kanjiapibase}${encodeURIComponent(ch)}`, { signal: merged.signal })
          .then(async (res) => {
            if (res.status === 429 || res.status >= 500) {
              ratelimited = res.status === 429;
              serverfailed = true;
              kanjiapiblockeduntil =
                Date.now() + parseretryafterms(res.headers.get('retry-after'), providercooldownms);
              return;
            }
            if (res.ok) {
              kanjimap[ch] = await res.json();
            }
          })
          .catch(() => {
            serverfailed = true;
          })
          .finally(() => {
            merged.cleanup();
          }),
      );
    }
    await Promise.all(jobs);
  }

  const loaded = Object.keys(kanjimap).length;
  if (loaded === 0) {
    return { ok: false, ratelimited: ratelimited, translations: null, romajis: null };
  }

  const romajis = [];
  for (let i = 0; i < texts.length; i += 1) {
    const line = texts[i];
    let kana = '';
    let prevreading = '';
    for (let j = 0; j < line.length; j += 1) {
      const ch = line[j];
      if (ch === '々' && prevreading) {
        kana += prevreading;
        continue;
      }
      if (Object.hasOwn(kanjimap, ch)) {
        const prevkanji = j > 0 && (kanjiregex.test(line[j - 1]) || line[j - 1] === '々');
        const nextkanji = j + 1 < line.length && (kanjiregex.test(line[j + 1]) || line[j + 1] === '々');
        const reading = pickkanjireading(kanjimap[ch], prevkanji || nextkanji);
        if (reading) {
          kana += reading;
          prevreading = reading;
          continue;
        }
      }
      kana += ch;
      prevreading = '';
    }
    romajis.push(romanizetext(kana));
  }

  // single missing obscure kanji (404) is non-fatal so we don't re-fetch the whole song forever
  return {
    ok: !serverfailed,
    ratelimited: ratelimited,
    translations: [],
    romajis: romajis,
  };
}

async function fetchbatch(texts, sourcelang, needromaji, signal) {
  if (texts.length === 0) {
    return { ok: true, ratelimited: false, translations: [], romajis: [] };
  }

  let googleres = { ok: false, ratelimited: false, translations: null, romajis: null };
  try {
    googleres = await fetchgooglebatch(texts, sourcelang, needromaji, signal);
  } catch (err) {
    if (signal && signal.aborted) {
      return { ok: false, ratelimited: false, translations: null, romajis: null };
    }
    console.warn('google translate request failed:', err.message);
  }
  if (googleres.ok || (signal && signal.aborted)) {
    return googleres;
  }

  try {
    let fallback;
    if (needromaji) {
      if (sourcelang === 'ja') {
        fallback = await fetchkanjiapibatch(texts, signal);
      } else {
        return googleres;
      }
    } else {
      fallback = await fetchmymemorybatch(texts, sourcelang, signal);
    }
    if (!fallback.ok && googleres.ratelimited && !fallback.ratelimited) {
      return { ...fallback, ratelimited: true };
    }
    return fallback;
  } catch (err) {
    if (signal && signal.aborted) {
      return { ok: false, ratelimited: false, translations: null, romajis: null };
    }
    console.warn(needromaji ? 'kanjiapi fallback failed:' : 'mymemory fallback failed:', err.message);
    return { ok: false, ratelimited: googleres.ratelimited, translations: null, romajis: null };
  }
}

function getlineentries(paragraph) {
  if (Array.isArray(paragraph.lines) && paragraph.lines.length > 0) {
    const entries = [];
    let cursor = 0;
    for (let i = 0; i < paragraph.lines.length; i += 1) {
      const line = paragraph.lines[i];
      const count = line.text.split(/\s+/).filter(Boolean).length;
      entries.push({
        text: line.text,
        startms: line.startms,
        vocalendms: line.vocalendms,
        nextms: line.nextms,
        words: paragraph.words.slice(cursor, cursor + count),
      });
      cursor += count;
    }
    return entries;
  }

  return [
    {
      text: paragraph.words.map((w) => w.text).join(' '),
      startms: paragraph.startms,
      vocalendms: paragraph.endms,
      nextms: paragraph.endms,
      words: paragraph.words,
    },
  ];
}

function pacewords(newtext, startms, vocalendms, nextms, originalwords, preferexact, sametokenshape) {
  const words = String(newtext || '').split(/\s+/).filter(Boolean);
  if (words.length === 0) return [];
  if (startms === 0 && vocalendms === 0) {
    return words.map((w) => ({ text: w, timems: 0 }));
  }

  if (preferexact && sametokenshape && originalwords && originalwords.length === words.length) {
    const exact = [];
    for (let i = 0; i < words.length; i += 1) {
      exact.push({ text: words[i], timems: originalwords[i].timems });
    }
    return exact;
  }

  const firstms =
    originalwords && originalwords.length > 0 && originalwords[0].timems > startms
      ? originalwords[0].timems
      : startms;

  if (words.length === 1) {
    return [{ text: words[0], timems: firstms }];
  }

  // simultaneous line (nextms <= firstms): emit all words at firstms instead of spilling forward
  if (nextms > 0 && nextms <= firstms) {
    return words.map((w) => ({ text: w, timems: firstms }));
  }

  let totalweight = 0;
  const weights = [];
  for (let i = 0; i < words.length; i += 1) {
    const w = getwordweight(words[i]);
    weights.push(w);
    totalweight += w;
  }

  // keep words readable on short lines without dragging across long holds or spilling into the next line
  const rawspan = Math.max(0, vocalendms - firstms);
  const maxallowed =
    nextms > firstms
      ? Math.max(0, nextms - firstms - Math.min(120, Math.floor((nextms - firstms) * 0.25)))
      : Math.max(rawspan, totalweight * 190);
  if (maxallowed <= 0) {
    return words.map((w) => ({ text: w, timems: firstms }));
  }

  const minspan = totalweight * 190;
  const maxnatural = totalweight * 450;
  const targetspan = Math.min(maxallowed, Math.max(minspan, Math.min(Math.max(250, rawspan), maxnatural)));

  const out = [];
  let weightsofar = 0;
  let lasttime = firstms;
  for (let i = 0; i < words.length; i += 1) {
    const timems = Math.max(lasttime, Math.round(firstms + (weightsofar / totalweight) * targetspan));
    out.push({ text: words[i], timems: timems });
    lasttime = timems;
    weightsofar += weights[i];
  }
  return out;
}

function normalizepunctuation(text) {
  return String(text || '')
    .replace(/[、，]/g, ', ')
    .replace(/[。．]/g, '. ')
    .replace(/！/g, '! ')
    .replace(/？/g, '? ')
    .replace(/；/g, '; ')
    .replace(/：/g, ': ')
    .replace(/…/g, '... ')
    .replace(/・/g, ' ')
    .replace(/(\.{2,})(?=[^\s.…"'”’)\]])/g, '$1 ')
    .replace(/([,;!?])(?=[^\s\d,;!?…"'”’)\]])/g, '$1 ')
    .replace(/([^\s\d.]{2,})\.(?=[^\s\d,.!?…"'”’)\]])/g, '$1. ')
    .replace(/\s+/g, ' ')
    .trim();
}

function hassametokenshape(entrytext, transformedtext) {
  const origparts = entrytext.split(/\s+/).filter(Boolean);
  const newparts = transformedtext.split(/\s+/).filter(Boolean);
  if (origparts.length !== newparts.length) return false;
  const normalizedorig = normalizepunctuation(entrytext).split(/\s+/).filter(Boolean);
  return normalizedorig.length === origparts.length;
}

function wordslen(words) {
  let len = 0;
  for (let i = 0; i < words.length; i += 1) {
    len += words[i].text.length;
    if (i > 0) len += 1;
  }
  return len;
}

function splitlinewords(words) {
  if (words.length <= maxparawords && wordslen(words) <= maxparachars) {
    return [words];
  }

  // prefer splitting after sentence endings, then commas/semicolons/colons
  const sentences = [];
  let current = [];
  for (let i = 0; i < words.length; i += 1) {
    current.push(words[i]);
    if (/[.!?…]["'”’)\]]*$/.test(words[i].text)) {
      sentences.push(current);
      current = [];
    }
  }
  if (current.length > 0) sentences.push(current);

  const pieces = [];
  for (let i = 0; i < sentences.length; i += 1) {
    const part = sentences[i];
    if (part.length <= maxparawords && wordslen(part) <= maxparachars) {
      pieces.push(part);
      continue;
    }
    let clause = [];
    for (let j = 0; j < part.length; j += 1) {
      clause.push(part[j]);
      const isbreak = /[,;:]["'”’)\]]*$/.test(part[j].text);
      if (isbreak || j === part.length - 1) {
        let chunk = [];
        for (let k = 0; k < clause.length; k += 1) {
          const w = clause[k];
          const nextlen = chunk.length === 0 ? w.text.length : wordslen(chunk) + 1 + w.text.length;
          if (chunk.length > 0 && (chunk.length >= maxparawords || nextlen > maxparachars)) {
            pieces.push(chunk);
            chunk = [];
          }
          chunk.push(w);
        }
        if (chunk.length > 0) pieces.push(chunk);
        clause = [];
      }
    }
  }

  return pieces.length > 0 ? pieces : [words];
}

function packparagraphs(slots, origstartms, origendms) {
  const chunks = [];
  let lasttime = 0;
  for (let i = 0; i < slots.length; i += 1) {
    const rawwords = slots[i].words;
    if (rawwords.length === 0) continue;
    const mono = [];
    for (let j = 0; j < rawwords.length; j += 1) {
      const wt = Math.max(lasttime, rawwords[j].timems);
      mono.push({ text: rawwords[j].text, timems: wt });
      lasttime = wt;
    }
    const split = splitlinewords(mono);
    for (let j = 0; j < split.length; j += 1) {
      chunks.push(split[j]);
    }
  }

  const groups = [];
  let current = null;
  for (let i = 0; i < chunks.length; i += 1) {
    const chunk = chunks[i];
    const chunklen = wordslen(chunk);
    const toobig =
      !current ||
      current.linecount >= maxparalines ||
      current.words.length + chunk.length > maxparawords ||
      wordslen(current.words) + 1 + chunklen > maxparachars;
    if (toobig) {
      current = { words: [], linecount: 0 };
      groups.push(current);
    }
    for (let j = 0; j < chunk.length; j += 1) {
      current.words.push(chunk[j]);
    }
    current.linecount += 1;
  }

  const out = [];
  for (let i = 0; i < groups.length; i += 1) {
    const words = groups[i].words;
    if (origstartms === 0 && origendms === 0) {
      out.push({ startms: 0, endms: 0, words: words });
      continue;
    }
    const startms = words[0].timems;
    const lastwordtime = words[words.length - 1].timems;
    let endms = Math.max(origendms, lastwordtime);
    if (i + 1 < groups.length) {
      const nextstart = groups[i + 1].words[0].timems;
      endms = Math.min(nextstart, lastwordtime + 2500);
    }
    out.push({ startms: startms, endms: Math.max(startms, endms), words: words });
  }
  return out;
}

function buildbaseparagraphlines(lyrics, isromaji) {
  const paragraphlines = [];
  for (let i = 0; i < lyrics.paragraphs.length; i += 1) {
    const entries = getlineentries(lyrics.paragraphs[i]);
    const slots = [];
    for (let j = 0; j < entries.length; j += 1) {
      const entry = entries[j];
      let basewords = entry.words;
      if (isromaji) {
        const cleanentry = compactcjkspaces(entry.text);
        const text = normalizepunctuation(romanizetext(cleanentry));
        basewords = text
          ? pacewords(text, entry.startms, entry.vocalendms, entry.nextms, entry.words, true, hassametokenshape(cleanentry, text))
          : [];
      }
      slots.push({ entry: entry, words: basewords });
    }
    paragraphlines.push(slots);
  }
  return paragraphlines;
}

function packallparagraphs(lyrics, paragraphlines) {
  const paragraphs = [];
  for (let i = 0; i < lyrics.paragraphs.length; i += 1) {
    const p = lyrics.paragraphs[i];
    const packed = packparagraphs(paragraphlines[i], p.startms, p.endms);
    for (let k = 0; k < packed.length; k += 1) {
      paragraphs.push(packed[k]);
    }
  }
  return paragraphs;
}

function buildromajilyrics(lyrics) {
  const paragraphlines = buildbaseparagraphlines(lyrics, true);
  return { ...lyrics, textmode: 'romaji', paragraphs: packallparagraphs(lyrics, paragraphlines) };
}

async function transformbylines(lyrics, mode, isromaji, signal) {
  const songlang = detectsonglanguage(lyrics.paragraphs);
  const paragraphlines = buildbaseparagraphlines(lyrics, isromaji);
  const groups = Object.create(null);
  const dedup = Object.create(null);

  for (let i = 0; i < paragraphlines.length; i += 1) {
    const slots = paragraphlines[i];
    for (let j = 0; j < slots.length; j += 1) {
      const entry = slots[j].entry;
      const querytext = compactcjkspaces(entry.text);
      if (isromaji && !kanjiregex.test(querytext)) continue;
      let lang = detectlinelang(querytext, songlang);
      // include latin-script languages (indonesian, spanish, french, etc.) in translation mode
      if (!lang && !isromaji && /\p{L}/u.test(querytext) && !islikelyenglish(querytext)) {
        lang = 'auto';
      }
      if (!lang) continue;
      if (!groups[lang]) {
        groups[lang] = [];
        dedup[lang] = Object.create(null);
      }
      // deduplicate repeated chorus lines within one request
      if (!dedup[lang][querytext]) {
        const groupitem = { text: querytext, targets: [] };
        dedup[lang][querytext] = groupitem;
        groups[lang].push(groupitem);
      }
      dedup[lang][querytext].targets.push({ pindex: i, lindex: j });
    }
  }

  const allbatches = [];
  const langs = Object.keys(groups);
  for (let i = 0; i < langs.length; i += 1) {
    const lang = langs[i];
    const batches = splitintobatches(groups[lang]);
    for (let b = 0; b < batches.length; b += 1) {
      allbatches.push({ lang: lang, batch: batches[b] });
    }
  }

  let hitquota = false;
  let anyfailed = false;
  let hadanydata = false;

  for (let i = 0; i < allbatches.length; i += batchconcurrency) {
    if (signal && signal.aborted) break;
    const end = Math.min(i + batchconcurrency, allbatches.length);
    const jobs = [];
    for (let b = i; b < end; b += 1) {
      const entry = allbatches[b];
      const texts = entry.batch.map((item) => item.text);
      jobs.push(
        fetchbatch(texts, entry.lang, isromaji, signal).then((res) => {
          if (res.ratelimited) hitquota = true;
          if (!res.ok) anyfailed = true;
          if (!res.translations && !res.romajis) return;
          hadanydata = true;
          for (let k = 0; k < entry.batch.length; k += 1) {
            const rawnext = isromaji ? res.romajis && res.romajis[k] : res.translations && res.translations[k];
            const nexttext = normalizepunctuation(isromaji ? romanizetext(rawnext) : rawnext);
            if (!nexttext) continue;
            const targets = entry.batch[k].targets;
            for (let t = 0; t < targets.length; t += 1) {
              const slot = paragraphlines[targets[t].pindex][targets[t].lindex];
              const orig = slot.entry;
              const cleanorig = compactcjkspaces(orig.text);
              if (!isromaji && nexttext.toLowerCase() === cleanorig.trim().toLowerCase()) {
                continue;
              }
              slot.words = pacewords(
                nexttext,
                orig.startms,
                orig.vocalendms,
                orig.nextms,
                orig.words,
                isromaji,
                isromaji && hassametokenshape(cleanorig, nexttext),
              );
            }
          }
        }),
      );
    }
    await Promise.all(jobs);
  }

  return {
    ok: !anyfailed,
    hadanydata: hadanydata,
    ratelimited: hitquota,
    result: { ...lyrics, textmode: mode, quotafinished: hitquota, paragraphs: packallparagraphs(lyrics, paragraphlines) },
  };
}

function haskanji(lyrics) {
  for (let i = 0; i < lyrics.paragraphs.length; i += 1) {
    const joined = lyrics.paragraphs[i].words.map((w) => w.text).join(' ');
    if (kanjiregex.test(joined)) return true;
  }
  return false;
}

export function transformlyrics(trackid, lyrics, mode) {
  if (!lyrics || lyrics.status !== 'ready' || mode === 'normal') {
    return lyrics;
  }

  const isromaji = mode === 'romaji';
  if (!isromaji && mode !== 'translation') {
    return lyrics;
  }

  const trackkey = `${trackid}::${lyrics.source}`;
  if (activetrackkey !== trackkey || activesource !== lyrics) {
    resetfortrack(trackkey, lyrics);
  }

  const slot = getslot(mode);
  if (isromaji && !haskanji(lyrics)) {
    if (!slot.result) {
      slot.result = buildromajilyrics(lyrics);
    }
    return slot.result;
  }

  if (slot.result && slot.failuntil === 0) {
    return slot.result;
  }

  if (slot.failuntil > 0 && Date.now() < slot.failuntil) {
    if (slot.result) {
      return slot.result;
    }
    if (isromaji) {
      return buildromajilyrics(lyrics);
    }
    return { ...lyrics, textmode: 'translation', quotafinished: slot.failquota };
  }

  if (!slot.loading) {
    slot.loading = true;
    const controller = new AbortController();
    slot.controller = controller;
    const myid = (slot.requestid += 1);
    transformbylines(lyrics, mode, isromaji, controller.signal)
      .then((outcome) => {
        if (myid !== slot.requestid || activetrackkey !== trackkey || activesource !== lyrics) return;
        // preserve prior partial result when a retry gets zero data (e.g. providers in cooldown)
        if (outcome.ok || outcome.hadanydata || !slot.result) {
          slot.result = outcome.result;
        }
        if (outcome.ok) {
          slot.failuntil = 0;
          slot.failquota = false;
        } else {
          slot.failuntil = Date.now() + retrycooldownms;
          slot.failquota = outcome.ratelimited;
        }
      })
      .catch((err) => {
        if (myid !== slot.requestid || activetrackkey !== trackkey || activesource !== lyrics) return;
        console.warn('transformlyrics failed:', err.message);
        slot.failuntil = Date.now() + retrycooldownms;
        slot.failquota = false;
      })
      .finally(() => {
        if (myid === slot.requestid) {
          slot.loading = false;
          slot.controller = null;
        }
      });
  }

  if (slot.result) {
    return slot.result;
  }
  // return instant offline romaji right away while kanji readings load in the background
  if (isromaji) {
    return buildromajilyrics(lyrics);
  }
  return { status: 'loading', source: 'en', synced: false, paragraphs: [] };
}
