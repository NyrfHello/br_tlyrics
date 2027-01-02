import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';

const execfileasync = promisify(execFile);
const fieldsep = '\x1e\x1f\x1e';

let lastplayername = null;
let audtoolmissing = false;

async function readaudtoolposition(filepath, status, durationms) {
  if (audtoolmissing || !filepath || (status !== 'Playing' && status !== 'Paused')) {
    return null;
  }
  const startedat = performance.now();
  try {
    const result = await execfileasync(
      'audtool',
      ['--current-song-filename', '--current-song-output-length-frames', '--playback-status'],
      { timeout: 500, maxBuffer: 64 * 1024 },
    );
    const capturedat = performance.now();
    const parts = result.stdout.replace(/\r?\n$/, '').split(/\r?\n/);
    if (parts.length !== 3) return null;
    if (parts[0] !== filepath || parts[2].trim().toLowerCase() !== status.toLowerCase()) return null;
    if (!/^\d+$/.test(parts[1].trim())) return null;
    const positionms = Number(parts[1].trim());
    if (!Number.isFinite(positionms) || positionms < 0) return null;
    if (durationms > 0 && positionms > durationms + 1000) return null;
    return {
      positionms: positionms,
      capturedat: capturedat,
      readlatencyms: Math.max(0, Math.round(capturedat - startedat)),
    };
  } catch (err) {
    if (err && err.code === 'ENOENT') {
      audtoolmissing = true;
    }
    return null;
  }
}

function safefilepath(fileurl) {
  if (!fileurl || !fileurl.startsWith('file://')) {
    return null;
  }
  try {
    // encode bare %, #, and ? so fileURLToPath does not throw or truncate local filenames
    const encoded = fileurl
      .replace(/%(?![0-9A-Fa-f]{2})/g, '%25')
      .replace(/#/g, '%23')
      .replace(/\?/g, '%3F');
    return fileURLToPath(encoded);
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

  let status = parts[0] || 'Stopped';
  let positionms = convertmicrostoms(parts[1]);
  const durationms = convertmicrostoms(parts[2]);
  const title = parts[3] || '';
  const artist = parts[4] || '';
  const album = parts[5] || '';
  const url = parts[6] || '';
  const filepath = safefilepath(url);
  let finalcapturedat = capturedat;
  let finalreadlatencyms = readlatencyms;
  let precise = false;

  // audacious mpris position steps in ~250ms chunks; audtool reports live millisecond output position
  if (playername === 'audacious' || playername.startsWith('audacious.')) {
    const exact = await readaudtoolposition(filepath, status, durationms);
    if (exact) {
      positionms = exact.positionms;
      finalcapturedat = exact.capturedat;
      finalreadlatencyms = exact.readlatencyms;
      precise = true;
    }
  }

  const trackid = url
    ? `${url}::${artist}::${title}`
    : `${artist}::${title}::${album}`;

  return {
    player: playername,
    status: status,
    positionms: positionms,
    durationms: durationms,
    precise: precise,
    readlatencyms: finalreadlatencyms,
    capturedat: finalcapturedat,
    track: {
      id: trackid,
      title: title,
      artist: artist,
      album: album,
      filepath: filepath,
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
    lastplayername = null;
    return null;
  }

  if (players.length === 0) {
    lastplayername = null;
    return null;
  }

  // probe all players in parallel so one stalled player cannot block the rest
  const settled = await Promise.allSettled(players.map((name) => readplayerinfo(name)));
  const infos = [];
  for (let i = 0; i < settled.length; i += 1) {
    if (settled[i].status !== 'fulfilled') continue;
    const info = settled[i].value;
    if (!info || (!info.track.title && !info.track.filepath)) continue;
    infos.push(info);
  }

  if (infos.length === 0) {
    lastplayername = null;
    return null;
  }

  // prefer previously active player while playing, then any playing, then previously active paused
  let chosen = null;
  for (let i = 0; i < infos.length; i += 1) {
    if (infos[i].player === lastplayername && infos[i].status === 'Playing') {
      chosen = infos[i];
      break;
    }
  }
  if (!chosen) {
    for (let i = 0; i < infos.length; i += 1) {
      if (infos[i].status === 'Playing') {
        chosen = infos[i];
        break;
      }
    }
  }
  if (!chosen) {
    for (let i = 0; i < infos.length; i += 1) {
      if (infos[i].player === lastplayername) {
        chosen = infos[i];
        break;
      }
    }
  }
  if (!chosen) {
    chosen = infos[0];
  }

  lastplayername = chosen.player;
  return chosen;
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
    // player may have closed; clear stale name and retry once against a newly discovered player
    const prevtarget = target;
    lastplayername = null;
    const rediscovered = await readactiveplayer();
    if (!rediscovered) {
      return { ok: false, status: 404 };
    }
    if (rediscovered.player !== prevtarget) {
      try {
        await execfileasync('playerctl', ['-p', rediscovered.player, ...controlcommands[action]], { timeout: 1500 });
        return { ok: true, status: 200 };
      } catch (retryerr) {
        console.warn(`playerctl ${action} retry failed:`, retryerr.message);
        return { ok: false, status: 500 };
      }
    }
    console.warn(`playerctl ${action} failed:`, err.message);
    return { ok: false, status: 500 };
  }
}
