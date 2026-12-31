import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { readactiveplayer, controlplayer } from './lib/player.mjs';
import { getlyricsfortrack } from './lib/lyrics.mjs';
import { transformlyrics } from './lib/text-modes.mjs';

const host = '127.0.0.1';
const port = Number(process.env.PORT) || 3000;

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
  '/fonts/LiberationSansNarrow-Bold.ttf': {
    file: 'fonts/LiberationSansNarrow-Bold.ttf',
    type: 'font/ttf',
    cache: 'public, max-age=86400',
  },
};

const bootid = Date.now();
let inflightplayer = null;
let stateseq = 0;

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
  const rawlyrics = getlyricsfortrack(active.track, active.durationms);
  const lyrics = transformlyrics(active.track.id, rawlyrics, mode);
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
      track: {
        id: active.track.id,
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
      throw new Error('body too large');
    }
    chunks.push(chunk);
  }
  const text = Buffer.concat(chunks).toString('utf8');
  return text ? JSON.parse(text) : {};
}

async function handleapicontrol(req, res) {
  const origin = req.headers.origin;
  if (origin && origin !== `http://${host}:${port}`) {
    sendjson(res, 403, { ok: false }, false);
    return;
  }

  let body;
  try {
    body = await readsmalljson(req);
  } catch {
    sendjson(res, 400, { ok: false }, false);
    return;
  }

  const action = body && typeof body.action === 'string' ? body.action : '';
  const result = await controlplayer(action);
  sendjson(res, result.status, { ok: result.ok }, false);
}

async function handlerequest(req, res) {
  try {
    const url = new URL(req.url || '/', `http://${host}:${port}`);
    const pathname = url.pathname;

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
    if (!res.headersSent) {
      res.writeHead(400, { 'Content-Type': 'text/plain; charset=utf-8' });
    }
    res.end('Bad Request');
  }
}

const server = http.createServer(handlerequest);

server.on('error', (err) => {
  console.error(`server error on http://${host}:${port}:`, err.message);
  process.exit(1);
});

server.listen(port, host, () => {
  console.log(`br#tlyrics running at http://${host}:${port}`);
});
