import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { parselrc } from '../lib/lrc.mjs';
import { packagelyrics, getwordweight } from '../lib/paragraphs.mjs';
import { getlyricsfortrack } from '../lib/lyrics.mjs';
import { fetchlrcliblyrics } from '../lib/lrclib.mjs';
import { parsettml } from '../lib/ttml.mjs';
import { romanizetext, detectlanguage, transformlyrics } from '../lib/text-modes.mjs';
import { compactcjkspaces, normalizetargetlang } from '../lib/shared.mjs';

function waituntil(fn, timeoutms = 3000) {
  return new Promise((resolve, reject) => {
    const start = performance.now();
    const tick = () => {
      const val = fn();
      if (val) {
        resolve(val);
        return;
      }
      if (performance.now() - start >= timeoutms) {
        reject(new Error('timed out waiting for condition'));
        return;
      }
      setTimeout(tick, 15);
    };
    tick();
  });
}

test('parselrc handles offsets, chorus repeats, break stamps, cjk, and malformed tags', () => {
  assert.equal(parselrc('[offset:+1500]\n[00:10.00]hi').lines[0].timems, 8500);
  assert.equal(parselrc('[00:10.00]hi\n[offset:+1500]').lines[0].timems, 8500);

  // positive offset chorus repeat uses unclamped shiftms so the 1s word gap stays intact (5000, 6000)
  const offrepeat = parselrc('[offset:+5000]\n[00:02.00][00:10.00]<00:02.00>hi <00:03.00>there').lines;
  assert.equal(offrepeat[1].timems, 5000);
  assert.deepEqual(offrepeat[1].timedwords.map((w) => w.timems), [5000, 6000]);

  // multi-stamp chorus break line attaches to the matching earlier entry
  const chorusbreak = parselrc('[00:10.00][01:10.00]chorus\n[00:15.00]\n[01:15.00]').lines;
  assert.equal(chorusbreak[0].endtimems, 15000);
  assert.equal(chorusbreak[1].endtimems, 75000);

  const cjk = parselrc('[00:10.00]<00:10.00>愛<00:10.40>し<00:10.80>て<00:11.20>る').lines[0];
  assert.equal(cjk.timedwords.length, 4);
  assert.equal(cjk.endtimems, 11200);

  const glued = parselrc('[00:10.00]<00:10.00>fore<00:10.60>ver<00:11.40>more').lines[0];
  assert.equal(glued.timedwords[0].text, 'forevermore');
  assert.equal(glued.endtimems, 11400);

  assert.equal(parselrc('[00:60.00]bad').synced, false);
  assert.equal(parselrc('[00:10.1234]good').lines[0].timems, 10123);
  assert.equal(parselrc('[00:10.00]<00:10.00>v1: hello').lines[0].text, 'hello');
  assert.equal(parselrc('[00:10.00]♪').lines.length, 0);
  assert.equal(parselrc('[00:00.00]🎶\n[00:06.71]first\n[00:09.00]second').lines[0].timems, 6710);
  assert.equal(parselrc('[00:10.00]🎵🎼').lines.length, 0);
  assert.equal(parselrc('\ufeff[00:01.00]bom ok').lines[0].text, 'bom ok');
});

test('packagelyrics handles simultaneous lines, 1-line downgrade, break cutoff, and weights', () => {
  const single = packagelyrics('sidecar', parselrc('[00:05.00]only one line'));
  assert.equal(single.synced, false);
  assert.equal(single.wordsynced, false);
  assert.equal(single.paragraphs[0].startms, 0);
  assert.equal(single.paragraphs[0].words[0].timems, 0);

  const samets = packagelyrics('t', parselrc('[00:10.00]oh my god yeah\n[00:10.00]next'));
  assert.ok(samets.paragraphs[0].words.every((w) => w.timems === 10000));

  const shortgap = packagelyrics('t', parselrc('[00:10.00]I know\n[00:20.00]next'));
  assert.equal(shortgap.paragraphs.length, 2);
  assert.ok(shortgap.paragraphs[0].lines[0].vocalendms <= 11100);

  const withbreak = packagelyrics('lrclib', parselrc('[00:48.48]stress relief\n[00:53.26]\n[01:02.18]again'));
  assert.equal(withbreak.paragraphs[0].endms, 53260);
  // line-level lyrics estimate word-by-word timing within the line span
  assert.ok(withbreak.paragraphs[0].words[0].timems === 48480);
  assert.ok(withbreak.paragraphs[0].words[1].timems > 48480);

  // word-synced elrc keeps exact per-word timestamps
  const elrc = packagelyrics('embedded', parselrc('[00:10.00]<00:10.00>hold <00:13.00>me\n[00:15.00]<00:15.00>now'));
  assert.deepEqual(elrc.paragraphs[0].words.map((w) => w.timems), [10000, 13000, 15000]);

  const pickup = packagelyrics('t', parselrc('[00:10.00]first\n\n[00:10.50]<00:09.00>pickup'));
  assert.ok(pickup.paragraphs[1].startms >= pickup.paragraphs[0].startms);

  // 1-word continuation lines without a real break merge into neighbor instead of stranding alone
  const orphan = packagelyrics(
    'lrclib',
    parselrc(
      "[00:10.00]When you say you love me, that make me crazy\n[00:13.00]Haha\n[00:14.00]Don't go look at me with that look in your eye",
    ),
  );
  assert.ok(orphan.paragraphs.every((p) => p.words.length > 1));

  // 1-word line separated by a real gap stays standalone
  const standalone = packagelyrics('lrclib', parselrc('[00:10.00]first full lyric line here\n[00:20.00]Discord!\n[00:30.00]second full lyric line here'));
  assert.equal(standalone.paragraphs.length, 3);
  assert.equal(standalone.paragraphs[1].words[0].text, 'Discord!');

  // coarse whole-second line-synced tags are flagged so millisecond-accurate ttml can upgrade them
  const coarse = packagelyrics('embedded', parselrc('[00:09.00]a\n[00:11.00]b\n[00:17.00]c\n[00:20.00]d'));
  const precise = packagelyrics('ttml', parselrc('[00:09.69]a\n[00:11.27]b\n[00:16.66]c\n[00:20.18]d'));
  assert.equal(coarse.coarsesynced, true);
  assert.equal(precise.coarsesynced, false);

  assert.equal(getwordweight('café'), 2);
  assert.equal(getwordweight('time'), 1);
  assert.equal(getwordweight('...'), 1);
});

test('parsettml handles word spans, syllable glue, nested x-bg, line mode, cjk, and duration check', () => {
  const wordxml = `<tt><body><div begin="1.0" end="5.0"><p begin="1.000" end="3.500"><span begin="1.000" end="1.250">long</span> <span begin="1.500" end="2.000">ba</span><span begin="2.000" end="3.500">by</span> <span ttm:role="x-bg"><span begin="1.600" end="3.000">(bg echo)</span></span></p></div><div><p begin="4.000" end="5.000"><span begin="4.000" end="4.400">愛</span><span begin="4.400" end="4.900">し</span></p></div></body></tt>`;
  const parsed = parsettml(wordxml, 10000);
  assert.equal(parsed.synced, true);
  assert.equal(parsed.lines.length, 2);
  assert.equal(parsed.lines[0].text, 'long baby');
  assert.deepEqual(parsed.lines[0].timedwords.map((w) => w.timems), [1000, 1500]);
  assert.equal(parsed.lines[0].endtimems, 3500);
  assert.equal(parsed.lines[1].blankbefore, true);
  assert.equal(parsed.lines[1].timedwords.length, 2);

  const linexml = `<tt><body dur="3:00.000"><div><p begin="10.500" end="13.250">hello &amp; world</p><p begin="14.000" end="16.000">second</p></div></body></tt>`;
  const lineparsed = parsettml(linexml, 180000);
  assert.equal(lineparsed.lines[0].text, 'hello & world');
  assert.equal(lineparsed.lines[0].timedwords, null);
  assert.equal(lineparsed.lines[0].endtimems, 13250);

  // mismatched body duration is rejected
  assert.equal(parsettml(linexml, 60000).lines.length, 0);

  // <br/> keeps words separated instead of gluing them together
  const brxml = `<tt><body><div><p begin="1.0" end="4.0">hello<br/>world</p><p begin="5.0" end="7.0">next</p></div></body></tt>`;
  assert.equal(parsettml(brxml, 10000).lines[0].text, 'hello world');

  // unsorted sections clear stale blankbefore flags after sorting
  const unsortedxml = `<tt><body><div><p begin="10.0" end="12.0">late</p></div><div><p begin="2.0" end="4.0">early</p></div></body></tt>`;
  const unsortedparsed = parsettml(unsortedxml, 20000);
  assert.equal(unsortedparsed.lines[0].text, 'early');
  assert.equal(unsortedparsed.lines[0].blankbefore, false);

  // offset time units (s, ms, m) are parsed cleanly
  const unitxml = `<tt><body><div><p begin="1.5s" end="3.5s">one</p><p begin="4500ms" end="6000ms">two</p></div></body></tt>`;
  const unitparsed = parsettml(unitxml, 10000);
  assert.equal(unitparsed.lines.length, 2);
  assert.equal(unitparsed.lines[0].timems, 1500);
  assert.equal(unitparsed.lines[1].timems, 4500);
});

test('lrclib preserves dakuten, deduplicates overlap, skips bad syncedLyrics, and stops on 429', async () => {
  const origfetch = globalThis.fetch;
  const seen = [];
  const queue = [];
  globalThis.fetch = async (url) => {
    seen.push(String(url));
    return queue.shift()();
  };

  try {
    // 1. Japanese voiced vs unvoiced kana must not collide, duplicate tokens must not inflate, colon hint stripped
    queue.push(
      () => ({ status: 404, ok: false, headers: new Headers() }),
      () => ({
        status: 200,
        ok: true,
        headers: new Headers(),
        json: async () => [
          { trackName: 'か', artistName: 'Art', duration: 180, syncedLyrics: '[00:01.00]unvoiced\n[00:02.00]line' },
          { trackName: 'が', artistName: 'Art', duration: 180, syncedLyrics: '[00:01.00]voiced\n[00:02.00]line' },
        ],
      }),
    );
    const ja = await fetchlrcliblyrics({ title: 'が', artist: 'Art', album: '' }, 180000);
    assert.equal(ja.paragraphs[0].words[0].text, 'voiced');

    // 2. Duplicate query tokens must not score 1.0 against unrelated candidate; top unparseable synced skips to next
    queue.push(
      () => ({ status: 404, ok: false, headers: new Headers() }),
      () => ({
        status: 200,
        ok: true,
        headers: new Headers(),
        json: async () => [
          { trackName: 'love you now', artistName: 'Other', duration: 180, syncedLyrics: '[00:01.00]wrong\n[00:02.00]dup' },
          { trackName: 'love love love', artistName: 'Art', duration: 180, syncedLyrics: 'no stamps here' },
          { trackName: 'love love love', artistName: 'Art', duration: 180, syncedLyrics: '[00:01.00]good\n[00:05.00]match' },
        ],
      }),
    );
    const dup = await fetchlrcliblyrics({ title: 'love love love (vocal: gregor)', artist: 'Art', album: '' }, 180000);
    assert.equal(dup.paragraphs[0].words[0].text, 'good');

    // 3. Reject out-of-range synced timestamps (and their poisoned plainLyrics) even if declared duration matches
    queue.push(
      () => ({
        status: 200,
        ok: true,
        headers: new Headers(),
        json: async () => ({
          trackName: 'Mind Test',
          artistName: 'Art',
          duration: 170,
          syncedLyrics: '[00:00.74]reversed\n[06:05.80]too late',
          plainLyrics: 'reversed\ntoo late',
        }),
      }),
      () => ({
        status: 200,
        ok: true,
        headers: new Headers(),
        json: async () => [
          {
            trackName: 'Mind Test',
            artistName: 'Art',
            duration: 170,
            syncedLyrics: '[02:52.96]after end\n[06:05.86]way late',
            plainLyrics: 'after end\nway late',
          },
          {
            trackName: 'Mind Test',
            artistName: 'Art',
            duration: 170,
            syncedLyrics: '[00:03.00]good start\n[02:45.00]good end',
          },
        ],
      }),
    );
    const bounded = await fetchlrcliblyrics({ title: 'Mind Test', artist: 'Art', album: '' }, 170000);
    assert.equal(bounded.paragraphs[0].words[0].text, 'good');

    // 4. Re-upload title containing full title + artist matches only on tight duration (<=3s) and matching modifiers
    queue.push(
      () => ({ status: 404, ok: false, headers: new Headers() }),
      () => ({ status: 200, ok: true, headers: new Headers(), json: async () => [] }),
      () => ({ status: 200, ok: true, headers: new Headers(), json: async () => [] }),
      () => ({
        status: 200,
        ok: true,
        headers: new Headers(),
        json: async () => [
          {
            trackName: 'Mind Edit by Cool Band (Live)',
            artistName: 'Uploader',
            duration: 170,
            syncedLyrics: '[00:01.00]wrong live\n[00:05.00]end',
          },
          {
            trackName: 'Mind Edit by Cool Band Lyrics (no reverse)',
            artistName: 'Uploader',
            duration: 171,
            syncedLyrics: '[00:03.00]forward line\n[02:46.00]final line',
          },
        ],
      }),
    );
    const reup = await fetchlrcliblyrics({ title: 'Mind Edit', artist: 'Cool Band', album: '' }, 170000);
    assert.equal(reup.paragraphs[0].words[0].text, 'forward');

    // 5. Reject unrelated artist for exact 1-word title (including 1-token substring artist) and check album modifiers
    queue.push(
      () => ({ status: 404, ok: false, headers: new Headers() }),
      () => ({
        status: 200,
        ok: true,
        headers: new Headers(),
        json: async () => [
          {
            trackName: 'Home',
            artistName: 'Completely Different Band',
            duration: 185,
            syncedLyrics: '[00:01.00]wrong artist\n[00:05.00]oops',
          },
          {
            trackName: 'Home',
            artistName: 'Nat King Cole',
            duration: 180,
            syncedLyrics: '[00:01.00]wrong king\n[00:05.00]oops',
          },
        ],
      }),
      () => ({
        status: 200,
        ok: true,
        headers: new Headers(),
        json: async () => [],
      }),
      () => ({
        status: 200,
        ok: true,
        headers: new Headers(),
        json: async () => [],
      }),
    );
    const wrongart = await fetchlrcliblyrics({ title: 'Home', artist: 'King', album: '' }, 180000);
    assert.equal(wrongart, null);

    queue.push(
      () => ({ status: 404, ok: false, headers: new Headers() }),
      () => ({ status: 200, ok: true, headers: new Headers(), json: async () => [] }),
      () => ({ status: 200, ok: true, headers: new Headers(), json: async () => [] }),
      () => ({
        status: 200,
        ok: true,
        headers: new Headers(),
        json: async () => [
          {
            trackName: 'Cool Song by Real Artist',
            albumName: 'Cool Song (Live)',
            artistName: 'Uploader',
            duration: 180,
            syncedLyrics: '[00:01.00]wrong live album\n[00:05.00]oops',
          },
        ],
      }),
    );
    const livealbum = await fetchlrcliblyrics({ title: 'Cool Song', artist: 'Real Artist', album: '' }, 180000);
    assert.equal(livealbum, null);

    // 6. 429 stops remaining fallback searches immediately
    const beforecount = seen.length;
    queue.push(() => ({ status: 429, ok: false, headers: new Headers({ 'retry-after': '1' }) }));
    const limited = await fetchlrcliblyrics({ title: 'RateTest', artist: 'Art', album: '' }, 180000);
    assert.equal(limited.ratelimited, true);
    assert.equal(seen.length - beforecount, 1);
  } finally {
    globalThis.fetch = origfetch;
  }
});

test('text-modes romanizes jamo/halfwidth, keeps per-mode slots, decodes entities, and checks 403 details', async () => {
  assert.equal(romanizetext('ㅋㅋㅋ'), 'kkk');
  assert.equal(romanizetext('ｱｲｳ'), 'aiu');
  assert.equal(romanizetext('シェ ジェ チェ ヴァ ツァ'), 'she je che va tsa');
  assert.equal(romanizetext('あっっ'), 'a');
  assert.equal(detectlanguage('안녕 あ'), 'ko');
  assert.equal(compactcjkspaces('東 京 の 夜'), '東京の夜');
  assert.equal(compactcjkspaces('日 々'), '日々');
  assert.equal(compactcjkspaces('안녕 친구야'), '안녕 친구야');

  const origfetch = globalThis.fetch;
  globalThis.fetch = async (url) => {
    const u = String(url);
    if (u.includes('translate.googleapis.com')) {
      return { status: 500, ok: false, headers: new Headers() };
    }
    if (u.includes('autodetect')) {
      return {
        status: 200,
        ok: true,
        headers: new Headers(),
        json: async () => ({
          quotaFinished: false,
          responseStatus: 403,
          responseDetails: 'AUTH FAILURE',
          responseData: { translatedText: '' },
        }),
      };
    }
    const decoded = decodeURIComponent(u);
    const ismulti = decoded.includes('\n');
    return {
      status: 200,
      ok: true,
      headers: new Headers(),
      json: async () => ({
        quotaFinished: false,
        responseStatus: 200,
        responseData: { translatedText: ismulti ? 'I&#39;m here &amp; waiting\nworld' : 'I&#39;m here &amp; waiting' },
      }),
    };
  };

  try {
    // non-distinct 403 must NOT succeed as English passthrough
    const idpkg = packagelyrics('embedded', parselrc('[00:01.00]Jangan coba\n[00:05.00]atur gaya'));
    transformlyrics('id-403', idpkg, 'translation');
    await new Promise((r) => setTimeout(r, 80));
    const after403 = transformlyrics('id-403', idpkg, 'translation');
    assert.equal(after403.paragraphs[0].words[0].text, 'Jangan');

    // entity decoding + separate romaji/translation slots on same track don't thrash
    const kopkg = packagelyrics('embedded', parselrc('[00:01.00]안녕\n[00:05.00]세계'));
    const korom = transformlyrics('ko-slots', kopkg, 'romaji');
    transformlyrics('ko-slots', kopkg, 'translation');
    const kotrans = await waituntil(() => {
      const r = transformlyrics('ko-slots', kopkg, 'translation');
      return r.status === 'ready' ? r : null;
    });
    assert.equal(transformlyrics('ko-slots', kopkg, 'romaji'), korom);
    assert.equal(kotrans.paragraphs[0].words.map((w) => w.text).join(' '), "I'm here & waiting world");

    // simultaneous lines in translation do not spill past firstms
    const simp = packagelyrics('embedded', parselrc('[00:10.00]안녕\n[00:10.00]세계'));
    transformlyrics('sim-ko', simp, 'translation');
    const simres = await waituntil(() => {
      const r = transformlyrics('sim-ko', simp, 'translation');
      return r.status === 'ready' ? r : null;
    });
    assert.ok(simres.paragraphs[0].words.every((w) => w.timems === 10000));

    // held final word in word-synced song pins translated last word to real onset instead of dragging into the hold
    globalThis.fetch = async () => ({
      status: 200,
      ok: true,
      headers: new Headers(),
      json: async () => [[['Dengan menempelkannya pada Anda\n◆\nberikutnya']]],
    });
    const held = packagelyrics(
      'ttml',
      parselrc('[01:13.711]<01:13.711>By <01:13.991>the <01:14.220>glue <01:14.746>onto <01:15.711>you<01:19.162>\n[01:20.029]<01:20.029>next'),
    );
    transformlyrics('held-word', held, 'translation', 'id');
    const heldres = await waituntil(() => {
      const r = transformlyrics('held-word', held, 'translation', 'id');
      return r.status === 'ready' ? r : null;
    });
    assert.equal(heldres.paragraphs[0].words.at(-2).timems, 75711);

    // spaced word-synced CJK lines are compacted before hitting Google/kanjiapi
    const seenqueries = [];
    globalThis.fetch = async (url, opts) => {
      const u = String(url);
      if (u.includes('translate.googleapis.com')) {
        seenqueries.push(String(opts && opts.body ? opts.body.get('q') : ''));
        return {
          status: 200,
          ok: true,
          headers: new Headers(),
          json: async () => [[['Tokyo night\n◆\nnext'], [null, null, null, 'tōkyō no yoru\n◆\ntsugi']]],
        };
      }
      return { status: 500, ok: false, headers: new Headers() };
    };
    const cjksync = packagelyrics('ttml', parselrc('[00:01.00]<00:01.00>東<00:01.30>京<00:01.60>の<00:01.90>夜\n[00:03.00]次'));
    transformlyrics('cjk-compact', cjksync, 'romaji');
    await waituntil(() => {
      const r = transformlyrics('cjk-compact', cjksync, 'romaji');
      return r.paragraphs[0].words.map((w) => w.text).join(' ').includes('tōkyō');
    });
    assert.ok(seenqueries[0].includes('東京の夜'), `expected compacted query, got: ${seenqueries[0]}`);

    // target language normalization and non-English target (translates English lines, resets slot on target change)
    assert.equal(normalizetargetlang('zh-cn'), 'zh-CN');
    assert.equal(normalizetargetlang('mni-mtei'), 'mni-Mtei');
    assert.equal(normalizetargetlang('id'), 'id');
    assert.equal(normalizetargetlang('en&foo=1'), 'en');
    assert.equal(normalizetargetlang(''), 'en');

    const seenurls = [];
    globalThis.fetch = async (url) => {
      const u = String(url);
      seenurls.push(u);
      if (u.includes('tl=id')) {
        return {
          status: 200,
          ok: true,
          headers: new Headers(),
          json: async () => [[['halo sayang\n◆\naku mencintaimu']]],
        };
      }
      if (u.includes('tl=ja')) {
        return {
          status: 200,
          ok: true,
          headers: new Headers(),
          json: async () => [[['やあベイビー\n◆\n愛してる']]],
        };
      }
      return { status: 500, ok: false, headers: new Headers() };
    };
    const enpkg = packagelyrics('embedded', parselrc('[00:01.00]hello baby\n[00:05.00]I love you'));
    const loadingid = transformlyrics('en-targets', enpkg, 'translation', 'id');
    assert.equal(loadingid.status, 'loading');
    assert.equal(loadingid.targetlang, 'id');
    const idres = await waituntil(() => {
      const r = transformlyrics('en-targets', enpkg, 'translation', 'id');
      return r.status === 'ready' ? r : null;
    });
    assert.equal(idres.targetlang, 'id');
    assert.equal(idres.paragraphs[0].words.map((w) => w.text).join(' '), 'halo sayang');
    assert.equal(idres.paragraphs[1].words.map((w) => w.text).join(' '), 'aku mencintaimu');
    assert.ok(seenurls.some((u) => u.includes('tl=id')));

    // switching target from id to ja invalidates stale id slot and fetches ja
    const loadingja = transformlyrics('en-targets', enpkg, 'translation', 'ja');
    assert.equal(loadingja.status, 'loading');
    assert.equal(loadingja.targetlang, 'ja');
    const jares = await waituntil(() => {
      const r = transformlyrics('en-targets', enpkg, 'translation', 'ja');
      return r.status === 'ready' ? r : null;
    });
    assert.equal(jares.targetlang, 'ja');
    assert.equal(jares.paragraphs[0].words.map((w) => w.text).join(' '), 'やあベイビー');
    assert.equal(jares.paragraphs[1].words.map((w) => w.text).join(' '), '愛してる');

    // Japanese lyrics targeting ja skip external translation calls
    const beforeja = seenurls.length;
    const japkg = packagelyrics('embedded', parselrc('[00:01.00]こんにちは\n[00:05.00]ありがとう'));
    transformlyrics('ja-same', japkg, 'translation', 'ja');
    const jasameres = await waituntil(() => {
      const r = transformlyrics('ja-same', japkg, 'translation', 'ja');
      return r.status === 'ready' ? r : null;
    });
    assert.equal(jasameres.targetlang, 'ja');
    assert.equal(seenurls.length, beforeja);

    // normal-length translated line with a comma stays 1 paragraph instead of splitting into tiny chunks
    globalThis.fetch = async () => ({
      status: 200,
      ok: true,
      headers: new Headers(),
      json: async () => [[['Tolong, aku ingin menahannya seperti yang mereka lakukan di Texas\n◆\nIntuisi LoveGame, mainkan kartu']]],
    });
    const pfp = packagelyrics(
      'ttml',
      parselrc("[00:24.00]I wanna hold 'em like they do in Texas, please\n[00:32.00]LoveGame intuition, play the cards"),
    );
    transformlyrics('pf-para', pfp, 'translation', 'id');
    const pfres = await waituntil(() => {
      const r = transformlyrics('pf-para', pfp, 'translation', 'id');
      return r.status === 'ready' ? r : null;
    });
    assert.equal(pfres.paragraphs.length, pfp.paragraphs.length);
    assert.equal(pfres.paragraphs[0].words.map((w) => w.text).join(' '), 'Tolong, aku ingin menahannya seperti yang mereka lakukan di Texas');

    // Google 403 sets rate-limit flag (quotafinished) instead of failing silently (run last due to cooldown)
    globalThis.fetch = async (url) => {
      if (String(url).includes('translate.googleapis.com')) {
        return { status: 403, ok: false, headers: new Headers() };
      }
      return { status: 500, ok: false, headers: new Headers() };
    };
    const g403pkg = packagelyrics('embedded', parselrc('[00:01.00]こんにちは\n[00:05.00]世界'));
    transformlyrics('g-403-flag', g403pkg, 'translation');
    const g403res = await waituntil(() => {
      const r = transformlyrics('g-403-flag', g403pkg, 'translation');
      return r.status === 'ready' ? r : null;
    });
    assert.equal(g403res.quotafinished, true);
  } finally {
    globalThis.fetch = origfetch;
  }
});

test('live.js handles offline snapshot, recovery snap, non-finite positionms, and transition hold', async () => {
  let fakenow = 1000;
  const origperf = globalThis.performance;
  const origfetch = globalThis.fetch;
  Object.defineProperty(globalThis, 'performance', { value: { now: () => fakenow }, configurable: true });
  const responses = [];
  const requestedurls = [];
  globalThis.fetch = async (url) => {
    requestedurls.push(String(url));
    const next = responses.shift();
    if (next === 'throw') throw new Error('offline');
    return { ok: true, json: async () => next };
  };

  try {
    const live = await import(`../public/live.js?t=${Date.now()}`);
    const noop = () => {};
    responses.push({
      bootid: 1,
      seq: 1,
      readms: 0,
      hasplayer: true,
      player: 'audacious',
      status: 'Playing',
      positionms: 1000,
      durationms: 60000,
      track: { id: 'h1', title: 'Track', artist: 'A', album: '' },
      lyrics: {
        status: 'ready',
        source: 'embedded',
        synced: true,
        wordsynced: false,
        paragraphs: [{ startms: 500, endms: 10000, words: [{ text: 'hello', timems: 500 }, { text: 'world', timems: 2000 }] }],
      },
    });
    await live.polllivestate('normal', noop, noop);

    // 3 failures snapshot position at fakenow=2000 (2000ms) instead of jumping back to 1000ms
    fakenow = 2000;
    responses.push('throw', 'throw', 'throw');
    await live.polllivestate('normal', noop, noop);
    await live.polllivestate('normal', noop, noop);
    await live.polllivestate('normal', noop, noop);
    assert.equal(live.isserveroffline(), true);
    assert.equal(live.getlivedisplay(fakenow, 'title', 0).text, 'hello world');

    // non-finite positionms is rejected without NaN
    responses.push({
      bootid: 1,
      seq: 2,
      hasplayer: true,
      player: 'audacious',
      status: 'Playing',
      positionms: 'bad',
      durationms: 60000,
      track: { id: 'h1', title: 'Track', artist: 'A', album: '' },
      lyrics: { status: 'none', source: null, synced: false, paragraphs: [] },
    });
    await live.polllivestate('normal', noop, noop);
    assert.equal(live.getlivedisplay(fakenow, 'title', 0).text, 'hello world');

    // precise: true snaps drift >= 150ms immediately instead of waiting for 600ms mpris deadzone
    responses.push({
      bootid: 1,
      seq: 3,
      readms: 0,
      precise: true,
      hasplayer: true,
      player: 'audacious',
      status: 'Playing',
      positionms: 1000,
      durationms: 60000,
      track: { id: 'h2', title: 'Precise', artist: 'A', album: '' },
      lyrics: {
        status: 'ready',
        source: 'lrclib',
        synced: true,
        wordsynced: false,
        paragraphs: [
          {
            startms: 500,
            endms: 10000,
            words: [{ text: 'one', timems: 500 }, { text: 'two', timems: 1180 }],
          },
        ],
      },
    });
    await live.polllivestate('normal', noop, noop);
    assert.equal(live.getlivedisplay(fakenow, 'title', 0).text, 'one');
    responses.push({
      bootid: 1,
      seq: 4,
      readms: 0,
      precise: true,
      hasplayer: true,
      player: 'audacious',
      status: 'Playing',
      positionms: 1200,
      durationms: 60000,
      track: { id: 'h2', title: 'Precise', artist: 'A', album: '' },
      lyrics: {
        status: 'ready',
        source: 'lrclib',
        synced: true,
        wordsynced: false,
        paragraphs: [
          {
            startms: 500,
            endms: 10000,
            words: [{ text: 'one', timems: 500 }, { text: 'two', timems: 1180 }],
          },
        ],
      },
    });
    await live.polllivestate('normal', noop, noop);
    assert.equal(live.getlivedisplay(fakenow, 'title', 0).text, 'one two');

    // gaps under 5s keep the previous line instead of flashing the note; >=5s shows the note
    responses.push({
      bootid: 1,
      seq: 5,
      readms: 0,
      precise: true,
      hasplayer: true,
      player: 'audacious',
      status: 'Playing',
      positionms: 2500,
      durationms: 60000,
      track: { id: 'h3', title: 'Gaps', artist: 'A', album: '' },
      lyrics: {
        status: 'ready',
        source: 'lrclib',
        synced: true,
        wordsynced: false,
        paragraphs: [
          { startms: 500, endms: 2000, words: [{ text: 'short', timems: 500 }] },
          { startms: 6000, endms: 7000, words: [{ text: 'next', timems: 6000 }] },
          { startms: 13000, endms: 14000, words: [{ text: 'after', timems: 13000 }] },
        ],
      },
    });
    await live.polllivestate('normal', noop, noop);
    assert.equal(live.getlivedisplay(fakenow, 'note', 0).text, 'short');
    assert.equal(live.getlivedisplay(fakenow + 5000, 'note', 0).single, true);

    // translation poll forwards tl query param and displays selected target code
    responses.push({
      bootid: 1,
      seq: 6,
      readms: 0,
      precise: true,
      hasplayer: true,
      player: 'audacious',
      status: 'Playing',
      positionms: 1000,
      durationms: 60000,
      track: { id: 'h4', title: 'TL', artist: 'A', album: '' },
      lyrics: {
        status: 'ready',
        source: 'embedded',
        textmode: 'translation',
        targetlang: 'id',
        synced: true,
        wordsynced: false,
        paragraphs: [{ startms: 500, endms: 5000, words: [{ text: 'halo', timems: 500 }] }],
      },
    });
    await live.polllivestate('translation', noop, noop, 'id');
    assert.ok(requestedurls.at(-1).includes('mode=translation&tl=id'));
    assert.equal(live.getlivedisplay(fakenow, 'note', 0).source, 'embedded · id');
  } finally {
    Object.defineProperty(globalThis, 'performance', { value: origperf, configurable: true });
    globalThis.fetch = origfetch;
  }
});

test('server enforces Host/Origin/Sec-Fetch-Site/Content-Type, 413, localhost, and PORT=0', async () => {
  const child = spawn(process.execPath, ['server.mjs'], {
    env: { ...process.env, PORT: '0' },
    stdio: ['ignore', 'pipe', 'pipe'],
  });

  try {
    const port = await new Promise((resolve, reject) => {
      let buf = '';
      const ondata = (chunk) => {
        buf += chunk.toString('utf8');
        const m = buf.match(/http:\/\/127\.0\.0\.1:(\d+)/);
        if (m) resolve(Number(m[1]));
      };
      child.stdout.on('data', ondata);
      child.stderr.on('data', ondata);
      child.once('exit', (code) => reject(new Error(`server exited early: ${code} ${buf}`)));
    });

    function req(method, urlpath, headers, body) {
      return new Promise((resolve, reject) => {
        const r = http.request(
          { hostname: '127.0.0.1', port: port, path: urlpath, method: method, headers: headers },
          (res) => {
            const chunks = [];
            res.on('data', (c) => chunks.push(c));
            res.on('end', () => resolve({ status: res.statusCode, body: Buffer.concat(chunks).toString('utf8') }));
          },
        );
        r.on('error', reject);
        if (body !== undefined) r.write(body);
        r.end();
      });
    }

    const ok127 = await req('GET', '/api/state', { Host: `127.0.0.1:${port}` });
    assert.equal(ok127.status, 200);
    const state = JSON.parse(ok127.body);
    if (state.hasplayer && state.track) {
      assert.ok(!state.track.id.includes('file://'), 'track.id leaked file:// path');
    }

    assert.equal((await req('GET', '/api/state', { Host: `localhost:${port}` })).status, 200);
    assert.equal((await req('GET', '/api/state?mode=translation&tl=id', { Host: `127.0.0.1:${port}` })).status, 200);
    assert.equal((await req('GET', '/api/state', { Host: `evil.example:${port}` })).status, 403);
    assert.equal((await req('GET', '/api/state', { Host: `127.0.0.1:${port}`, 'Sec-Fetch-Site': 'cross-site' })).status, 403);
    assert.equal((await req('GET', '/api/state', { Host: `127.0.0.1:${port}`, Origin: 'https://evil.example' })).status, 403);
    assert.equal((await req('GET', '/fonts/LiberationSansNarrow-Bold.ttf', { Host: `127.0.0.1:${port}` })).status, 404);
    assert.equal(
      (await req('POST', '/api/control', { Host: `127.0.0.1:${port}`, 'Content-Type': 'text/plain' }, '{}')).status,
      415,
    );
    assert.equal(
      (await req('POST', '/api/control', { Host: `127.0.0.1:${port}`, Origin: `http://localhost:${port}`, 'Content-Type': 'application/json' }, JSON.stringify({ action: 'stop' }))).status,
      400,
    );
    assert.equal(
      (await req('POST', '/api/control', { Host: `127.0.0.1:${port}`, 'Content-Type': 'application/json' }, JSON.stringify({ action: 'a'.repeat(1100) }))).status,
      413,
    );
  } finally {
    child.kill('SIGTERM');
    await new Promise((r) => child.once('exit', r));
  }
});

test('lyrics upgrades coarse sidecar to precise ttml and keeps precise sidecar ahead of line ttml', async () => {
  const origfetch = globalThis.fetch;
  const tmpdir = await fs.mkdtemp(path.join(os.tmpdir(), 'brtlyrics-test-'));
  const coarseaudio = path.join(tmpdir, 'coarse.flac');
  const preciseaudio = path.join(tmpdir, 'precise.flac');
  await fs.writeFile(path.join(tmpdir, 'coarse.lrc'), '[00:09.00]one\n[00:11.00]two\n[00:17.00]three\n[00:20.00]four');
  await fs.writeFile(path.join(tmpdir, 'precise.lrc'), '[00:09.42]one\n[00:11.18]two\n[00:16.75]three\n[00:20.13]four');

  globalThis.fetch = async (url) => {
    if (String(url).includes('boidu.dev')) {
      return {
        status: 200,
        ok: true,
        headers: new Headers(),
        json: async () => ({
          ttml: '<tt><body dur="60.000"><div><p begin="9.690" end="11.200">one</p><p begin="11.270" end="13.000">two</p><p begin="16.660" end="18.000">three</p><p begin="20.180" end="22.000">four</p></div></body></tt>',
        }),
      };
    }
    return { status: 404, ok: false, headers: new Headers() };
  };

  try {
    const coarsetrack = { id: 'c1', title: 'Coarse', artist: 'Art', album: '', filepath: coarseaudio };
    getlyricsfortrack(coarsetrack, 60000, true);
    const coarseres = await waituntil(() => {
      const r = getlyricsfortrack(coarsetrack, 60000, true);
      return r.status === 'ready' ? r : null;
    });
    assert.equal(coarseres.source, 'ttml');
    assert.equal(coarseres.paragraphs[0].startms, 9690);

    const precisetrack = { id: 'p1', title: 'Precise', artist: 'Art', album: '', filepath: preciseaudio };
    getlyricsfortrack(precisetrack, 60000, true);
    const preciseres = await waituntil(() => {
      const r = getlyricsfortrack(precisetrack, 60000, true);
      return r.status === 'ready' ? r : null;
    });
    assert.equal(preciseres.source, 'sidecar');
    assert.equal(preciseres.paragraphs[0].startms, 9420);
  } finally {
    globalThis.fetch = origfetch;
    await fs.rm(tmpdir, { recursive: true, force: true });
  }
});
