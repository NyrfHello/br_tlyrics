import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { readActivePlayer } from './lib/player.mjs';
import { getLyricsForTrack } from './lib/lyrics.mjs';

const HOST = '127.0.0.1';
const PORT = Number(process.env.PORT) || 3000;

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const PUBLIC_DIR = path.join(__dirname, 'public');

// Only allow these exact files to be served
const ROUTES = {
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

function sendJson(res, statusCode, data, isHead) {
  const body = JSON.stringify(data);
  res.writeHead(statusCode, {
    'Content-Type': 'application/json; charset=utf-8',
    'Cache-Control': 'no-store',
  });
  if (isHead) {
    res.end();
  } else {
    res.end(body);
  }
}

async function handleApiState(res, isHead) {
  const active = await readActivePlayer();
  if (!active) {
    sendJson(res, 200, { hasPlayer: false }, isHead);
    return;
  }

  const lyrics = getLyricsForTrack(active.track, active.durationMs);
  sendJson(
    res,
    200,
    {
      hasPlayer: true,
      player: active.player,
      status: active.status,
      positionMs: active.positionMs,
      durationMs: active.durationMs,
      track: {
        id: active.track.id,
        title: active.track.title,
        artist: active.track.artist,
        album: active.track.album,
      },
      lyrics: lyrics,
    },
    isHead,
  );
}

async function handleRequest(req, res) {
  const isHead = req.method === 'HEAD';
  if (req.method !== 'GET' && !isHead) {
    res.writeHead(405, { 'Content-Type': 'text/plain; charset=utf-8' });
    res.end('Method Not Allowed');
    return;
  }

  const url = new URL(req.url || '/', `http://${HOST}:${PORT}`);
  const pathname = url.pathname;

  if (pathname === '/favicon.ico') {
    res.writeHead(204);
    res.end();
    return;
  }

  if (pathname === '/api/state') {
    await handleApiState(res, isHead);
    return;
  }

  if (!Object.hasOwn(ROUTES, pathname)) {
    res.writeHead(404, { 'Content-Type': 'text/plain; charset=utf-8' });
    res.end('Not Found');
    return;
  }

  const route = ROUTES[pathname];
  const filePath = path.join(PUBLIC_DIR, route.file);

  try {
    const content = await fs.readFile(filePath);
    res.writeHead(200, {
      'Content-Type': route.type,
      'Cache-Control': route.cache,
    });
    if (isHead) {
      res.end();
    } else {
      res.end(content);
    }
  } catch (err) {
    console.error(`Could not read ${route.file}:`, err.message);
    res.writeHead(500, { 'Content-Type': 'text/plain; charset=utf-8' });
    res.end('Internal Server Error');
  }
}

const server = http.createServer(handleRequest);

server.on('error', (err) => {
  console.error(`Server error on http://${HOST}:${PORT}:`, err.message);
  process.exit(1);
});

server.listen(PORT, HOST, () => {
  console.log(`br#tlyrics running at http://${HOST}:${PORT}`);
});
