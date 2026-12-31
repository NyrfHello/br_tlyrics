import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';

const execfileasync = promisify(execFile);
const fieldsep = '\x1f';

let lastplayername = null;

function safefilepath(fileurl) {
  if (!fileurl || !fileurl.startsWith('file://')) {
    return null;
  }
  try {
    // encode raw # and ? so fileURLToPath does not truncate local filenames
    return fileURLToPath(fileurl.replace(/#/g, '%23').replace(/\?/g, '%3F'));
  } catch {
    return null;
  }
}

// playerctl metadata prints times in microseconds, so divide by 1000 for ms
function convertmicrostoms(rawvalue) {
  const num = Number(rawvalue);
  if (!Number.isFinite(num) || num < 0) {
    return 0;
  }
  return Math.round(num / 1000);
}

async function readplayerinfo(playername) {
  const format = [
    '{{status}}',
    '{{position}}',
    '{{mpris:length}}',
    '{{xesam:title}}',
    '{{xesam:artist}}',
    '{{xesam:album}}',
    '{{xesam:url}}',
  ].join(fieldsep);

  const startedat = performance.now();
  const result = await execfileasync('playerctl', ['-p', playername, 'metadata', '--format', format], {
    timeout: 1500,
    maxBuffer: 1024 * 1024,
  });
  const capturedat = performance.now();
  const readlatencyms = Math.max(0, Math.round(capturedat - startedat));

  const parts = result.stdout.replace(/\r?\n$/, '').split(fieldsep);
  if (parts.length !== 7) {
    return null;
  }

  const status = parts[0] || 'Stopped';
  const positionms = convertmicrostoms(parts[1]);
  const durationms = convertmicrostoms(parts[2]);
  const title = parts[3] || '';
  const artist = parts[4] || '';
  const album = parts[5] || '';
  const url = parts[6] || '';

  const trackid = url
    ? `${url}::${artist}::${title}`
    : `${artist}::${title}::${album}`;

  return {
    player: playername,
    status: status,
    positionms: positionms,
    durationms: durationms,
    readlatencyms: readlatencyms,
    capturedat: capturedat,
    track: {
      id: trackid,
      title: title,
      artist: artist,
      album: album,
      filepath: safefilepath(url),
    },
  };
}

export async function readactiveplayer() {
  let players = [];
  try {
    const result = await execfileasync('playerctl', ['-l'], { timeout: 1000 });
    const lines = result.stdout.split(/\r?\n/);
    for (let i = 0; i < lines.length; i += 1) {
      const name = lines[i].trim();
      if (name) {
        players.push(name);
      }
    }
  } catch {
    return null;
  }

  if (players.length === 0) {
    return null;
  }

  // check the previously active player first so multi-player order doesn't flip mid-song
  if (lastplayername) {
    const previndex = players.indexOf(lastplayername);
    if (previndex > 0) {
      players.splice(previndex, 1);
      players.unshift(lastplayername);
    }
  }

  let fallback = null;
  for (let i = 0; i < players.length; i += 1) {
    try {
      const info = await readplayerinfo(players[i]);
      if (!info) continue;
      if (!info.track.title && !info.track.filepath) continue;
      if (info.status === 'Playing') {
        lastplayername = info.player;
        return info;
      }
      if (!fallback) {
        fallback = info;
      }
    } catch {
      // ignore players that closed or failed to reply
    }
  }

  if (fallback) {
    lastplayername = fallback.player;
  }
  return fallback;
}

const controlcommands = {
  toggle: ['play-pause'],
  next: ['next'],
  prev: ['previous'],
  back: ['position', '5-'],
  forward: ['position', '5+'],
};

export async function controlplayer(action) {
  if (!Object.hasOwn(controlcommands, action)) {
    return { ok: false, status: 400 };
  }

  let target = lastplayername;
  if (!target) {
    const active = await readactiveplayer();
    if (!active) {
      return { ok: false, status: 404 };
    }
    target = active.player;
  }

  try {
    await execfileasync('playerctl', ['-p', target, ...controlcommands[action]], { timeout: 1500 });
    return { ok: true, status: 200 };
  } catch (err) {
    console.warn(`playerctl ${action} failed:`, err.message);
    return { ok: false, status: 500 };
  }
}
