import http from 'node:http';
import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { readactiveplayer, controlplayer } from './lib/player.mjs';
import { getlyricsfortrack } from './lib/lyrics.mjs';
import { transformlyrics } from './lib/text-modes.mjs';
import { normalizetargetlang } from './lib/shared.mjs';

const host = '127.0.0.1';
const rawport = process.env.PORT;
const parsedport = rawport === undefined || rawport === '' ? 3000 : Number(rawport);
const port = Number.isInteger(parsedport) && parsedport >= 0 && parsedport <= 65535 ? parsedport : 3000;

const currentdir = path.dirname(fileURLToPath(import.meta.url));
const publicdir = path.join(currentdir, 'public');

// only allow these exact files to be served
const routes = {
  '/': { file: 'index.html', type: 'text/html; charset=utf-8', cache: 'no-store' },
  '/index.html': { file: 'index.html', type: 'text/html; charset=utf-8', cache: 'no-store' },
  '/styles.css': { file: 'styles.css', type: 'text/css; charset=utf-8', cache: 'no-store' },
  '/app.js': { file: 'app.js', type: 'text/javascript; charset=utf-8', cache: 'no-store' },
  '/constants.js': { file: 'constants.js', type: 'text/javascript; charset=utf-8', cache: 'no-store' },
  '/display.js': { file: 'display.js', type: 'text/javascript; charset=utf-8', cache: 'no-store' },
  '/demo.js': { file: 'demo.js', type: 'text/javascript; charset=utf-8', cache: 'no-store' },
  '/live.js': { file: 'live.js', type: 'text/javascript; charset=utf-8', cache: 'no-store' },
  '/fonts/LiberationSansNarrow-Regular.ttf': {
    file: 'fonts/LiberationSansNarrow-Regular.ttf',
    type: 'font/ttf',
    cache: 'public, max-age=86400',
  },
};

const bootid = Date.now();
let boundport = port;
let inflightplayer = null;
let stateseq = 0;

function allowedhosts() {
  return new Set([`127.0.0.1:${boundport}`, `localhost:${boundport}`]);
}

function allowedorigins() {
  return new Set([`http://127.0.0.1:${boundport}`, `http://localhost:${boundport}`]);
}

function islocalrequest(req) {
  const hostheader = String(req.headers.host || '').toLowerCase();
  if (!allowedhosts().has(hostheader)) return false;

  const fetchsite = String(req.headers['sec-fetch-site'] || '').toLowerCase();
  if (fetchsite === 'cross-site') return false;

  const origin = req.headers.origin;
  if (origin && !allowedorigins().has(String(origin).toLowerCase())) {
    return false;
  }

  return true;
}

function hashid(rawid) {
  return crypto.createHash('sha1').update(String(rawid || '')).digest('hex').slice(0, 16);
}

function readplayercoalesced() {
  if (!inflightplayer) {
    inflightplayer = readactiveplayer()
      .then((info) => {
        stateseq += 1;
        return { seq: stateseq, info: info };
      })
      .finally(() => {
        inflightplayer = null;
      });
  }
  return inflightplayer;
}

function sendjson(res, statuscode, data, ishead) {
  const body = JSON.stringify(data);
  res.writeHead(statuscode, {
    'Content-Type': 'application/json; charset=utf-8',
    'Cache-Control': 'no-store',
  });
  if (ishead) {
    res.end();
  } else {
    res.end(body);
  }
}

async function handleapistate(res, url, ishead) {
  if (ishead) {
    sendjson(res, 200, {}, true);
    return;
  }

  const snapshot = await readplayercoalesced();
  const active = snapshot.info;
  if (!active) {
    sendjson(res, 200, { bootid: bootid, seq: snapshot.seq, hasplayer: false }, false);
    return;
  }

  const rawmode = url.searchParams.get('mode');
  const mode = rawmode === 'romaji' || rawmode === 'translation' ? rawmode : 'normal';
  const targetlang = normalizetargetlang(url.searchParams.get('tl'));
  const rawlyrics = getlyricsfortrack(active.track, active.durationms, active.status === 'Playing');
  const lyrics = transformlyrics(active.track.id, rawlyrics, mode, targetlang);
  const serveragems = Math.max(0, Math.round(performance.now() - active.capturedat));
  const readms = Math.round(active.readlatencyms / 2) + serveragems;

  sendjson(
    res,
    200,
    {
      bootid: bootid,
      seq: snapshot.seq,
      readms: readms,
      hasplayer: true,
      player: active.player,
      status: active.status,
      positionms: active.positionms,
      durationms: active.durationms,
      precise: Boolean(active.precise),
      track: {
        id: hashid(active.track.id),
        title: active.track.title,
        artist: active.track.artist,
        album: active.track.album,
      },
      lyrics: lyrics,
    },
    false,
  );
}

async function readsmalljson(req) {
  const chunks = [];
  let size = 0;
  for await (const chunk of req) {
    size += chunk.length;
    if (size > 1024) {
      const err = new Error('body too large');
      err.statuscode = 413;
      throw err;
    }
    chunks.push(chunk);
  }
  const text = Buffer.concat(chunks).toString('utf8');
  return text ? JSON.parse(text) : {};
}

async function handleapicontrol(req, res) {
  const contenttype = String(req.headers['content-type'] || '').toLowerCase();
  if (!contenttype.startsWith('application/json')) {
    sendjson(res, 415, { ok: false }, false);
    return;
  }

  let body;
  try {
    body = await readsmalljson(req);
  } catch (err) {
    if (err && err.statuscode === 413) {
      res.writeHead(413, {
        'Content-Type': 'application/json; charset=utf-8',
        'Cache-Control': 'no-store',
        Connection: 'close',
      });
      res.end(JSON.stringify({ ok: false }));
      req.destroy();
      return;
    }
    sendjson(res, 400, { ok: false }, false);
    return;
  }

  const action = body && typeof body.action === 'string' ? body.action : '';
  const result = await controlplayer(action);
  sendjson(res, result.status, { ok: result.ok }, false);
}

async function handlerequest(req, res) {
  try {
    let url;
    try {
      url = new URL(req.url || '/', `http://${host}:${boundport}`);
    } catch {
      res.writeHead(400, { 'Content-Type': 'text/plain; charset=utf-8' });
      res.end('Bad Request');
      return;
    }
    const pathname = url.pathname;

    if (pathname.startsWith('/api/') && !islocalrequest(req)) {
      sendjson(res, 403, { ok: false }, req.method === 'HEAD');
      return;
    }

    if (req.method === 'POST' && pathname === '/api/control') {
      await handleapicontrol(req, res);
      return;
    }

    const ishead = req.method === 'HEAD';
    if (req.method !== 'GET' && !ishead) {
      res.writeHead(405, { 'Content-Type': 'text/plain; charset=utf-8' });
      res.end('Method Not Allowed');
      return;
    }

    if (pathname === '/favicon.ico') {
      res.writeHead(204);
      res.end();
      return;
    }

    if (pathname === '/api/state') {
      await handleapistate(res, url, ishead);
      return;
    }

    if (!Object.hasOwn(routes, pathname)) {
      res.writeHead(404, { 'Content-Type': 'text/plain; charset=utf-8' });
      res.end('Not Found');
      return;
    }

    const route = routes[pathname];
    const filepath = path.join(publicdir, route.file);

    try {
      const content = await fs.readFile(filepath);
      res.writeHead(200, {
        'Content-Type': route.type,
        'Cache-Control': route.cache,
      });
      if (ishead) {
        res.end();
      } else {
        res.end(content);
      }
    } catch (err) {
      console.error(`could not read ${route.file}:`, err.message);
      res.writeHead(500, { 'Content-Type': 'text/plain; charset=utf-8' });
      res.end('Internal Server Error');
    }
  } catch (err) {
    console.error('request error:', err.message);
    if (res.headersSent) {
      res.destroy();
      return;
    }
    res.writeHead(500, { 'Content-Type': 'text/plain; charset=utf-8' });
    res.end('Internal Server Error');
  }
}

const server = http.createServer(handlerequest);

server.on('error', (err) => {
  console.error(`server error on http://${host}:${boundport}:`, err.message);
  process.exit(1);
});

server.listen(port, host, () => {
  const addr = server.address();
  if (addr && typeof addr === 'object' && typeof addr.port === 'number') {
    boundport = addr.port;
  }
  console.log(`br#tlyrics running at http://${host}:${boundport}`);
});
