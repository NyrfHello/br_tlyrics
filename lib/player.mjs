import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';

const execFileAsync = promisify(execFile);

function safeFilePath(fileUrl) {
  if (!fileUrl || !fileUrl.startsWith('file://')) {
    return null;
  }
  try {
    return fileURLToPath(fileUrl);
  } catch {
    return null;
  }
}

// playerctl metadata prints times in microseconds, so divide by 1000 for ms
function convertMicrosToMs(rawValue) {
  const num = Number(rawValue);
  if (!Number.isFinite(num) || num < 0) {
    return 0;
  }
  return Math.round(num / 1000);
}

async function readPlayerInfo(playerName) {
  const format = [
    '{{status}}',
    '{{position}}',
    '{{mpris:length}}',
    '{{xesam:title}}',
    '{{xesam:artist}}',
    '{{xesam:album}}',
    '{{xesam:url}}',
  ].join('\n');

  const result = await execFileAsync('playerctl', ['-p', playerName, 'metadata', '--format', format], {
    timeout: 1500,
    maxBuffer: 1024 * 1024,
  });

  const parts = result.stdout.replace(/\r?\n$/, '').split('\n');
  if (parts.length < 7) {
    return null;
  }

  const status = parts[0] || 'Stopped';
  const positionMs = convertMicrosToMs(parts[1]);
  const durationMs = convertMicrosToMs(parts[2]);
  const title = parts[3] || '';
  const artist = parts[4] || '';
  const album = parts[5] || '';
  const url = parts[6] || '';

  return {
    player: playerName,
    status: status,
    positionMs: positionMs,
    durationMs: durationMs,
    track: {
      id: url || `${artist}::${title}::${album}`,
      title: title,
      artist: artist,
      album: album,
      filePath: safeFilePath(url),
    },
  };
}

export async function readActivePlayer() {
  let players = [];
  try {
    const result = await execFileAsync('playerctl', ['-l'], { timeout: 1000 });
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

  // Prefer whichever player is actively playing; otherwise use the first one
  let fallback = null;
  for (let i = 0; i < players.length; i += 1) {
    try {
      const info = await readPlayerInfo(players[i]);
      if (!info) continue;
      if (!info.track.title && !info.track.filePath) continue;
      if (info.status === 'Playing') {
        return info;
      }
      if (!fallback) {
        fallback = info;
      }
    } catch {
      // Ignore players that closed or failed to reply
    }
  }

  return fallback;
}
