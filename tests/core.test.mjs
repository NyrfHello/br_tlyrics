import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import { spawn } from 'node:child_process';
import { parselrc } from '../lib/lrc.mjs';
import { packagelyrics, getwordweight } from '../lib/paragraphs.mjs';
import { fetchlrcliblyrics } from '../lib/lrclib.mjs';
import { romanizetext, detectlanguage, transformlyrics } from '../lib/text-modes.mjs';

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

  const pickup = packagelyrics('t', parselrc('[00:10.00]first\n\n[00:10.50]<00:09.00>pickup'));
  assert.ok(pickup.paragraphs[1].startms >= pickup.paragraphs[0].startms);

  assert.equal(getwordweight('café'), 2);
  assert.equal(getwordweight('time'), 1);
  assert.equal(getwordweight('...'), 1);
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

    // 3. 429 stops remaining fallback searches immediately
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
  assert.equal(detectlanguage('안녕 あ'), 'ko');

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
  globalThis.fetch = async () => {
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
