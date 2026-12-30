import { bgcolors } from './constants.js';

const root = document.documentElement;
const body = document.body;
const box = document.getElementById('brat-box');
const stage = document.getElementById('stage');
const colorlabel = document.getElementById('color-label');
const stylelabel = document.getElementById('style-label');
const sourcelabel = document.getElementById('source-label');
const tracksep = document.getElementById('track-sep');
const tracklabel = document.getElementById('track-label');

// remember last drawn values so we don't redo dom work every frame
let lasttext = null;
let lastsingle = null;
let lastfontsize = null;
let lasthudsource = null;
let lasthudtrack = null;

// hidden copy of stage used to find the right font size without flickering the screen
const measure = document.createElement('div');
measure.className = 'stage stage-measure';
measure.setAttribute('aria-hidden', 'true');
document.body.appendChild(measure);

export function applybackground(index, autobw) {
  const theme = bgcolors[index];
  root.style.setProperty('--bg', theme.bg);
  root.style.setProperty('--ink', theme.ink);
  root.style.setProperty('--outline', theme.outline);
  root.style.setProperty('--hud-bg', theme.hudbg);
  root.style.setProperty('--hud-ink', theme.hudink);

  if (autobw) {
    colorlabel.textContent = `${theme.name} · auto b/w`;
  } else {
    colorlabel.textContent = `${theme.name} (${index + 1}/${bgcolors.length})`;
  }
}

export function sethudmeta(source, tracktext) {
  if (source === lasthudsource && tracktext === lasthudtrack) return;
  lasthudsource = source;
  lasthudtrack = tracktext;
  sourcelabel.textContent = source;

  if (tracktext) {
    tracksep.hidden = false;
    tracklabel.hidden = false;
    tracklabel.textContent = tracktext;
  } else {
    tracksep.hidden = true;
    tracklabel.hidden = true;
    tracklabel.textContent = '';
  }
}

function findbestfontsize(text, issingleword) {
  if (!text) return null;
  const padding = 40;
  const maxw = box.clientWidth - padding;
  const maxh = box.clientHeight - padding;
  if (maxw <= 0 || maxh <= 0) return null;

  measure.classList.toggle('single', issingleword);
  measure.style.width = `${maxw}px`;
  if (body.dataset.style === 'outline') {
    measure.style.webkitTextStroke = '0.12em var(--outline)';
  } else {
    measure.style.webkitTextStroke = '';
  }
  measure.textContent = text;

  let minsize = 18;
  let maxsize = Math.max(minsize, Math.floor(maxw * 0.36));
  let bestsize = minsize;

  while (minsize <= maxsize) {
    const mid = Math.floor((minsize + maxsize) / 2);
    measure.style.fontSize = `${mid}px`;
    if (measure.scrollHeight <= maxh && measure.scrollWidth <= maxw) {
      bestsize = mid;
      minsize = mid + 1;
    } else {
      maxsize = mid - 1;
    }
  }

  return bestsize;
}

export function refittext() {
  if (!lasttext) return;
  const size = findbestfontsize(lasttext, lastsingle);
  if (size !== null && size !== lastfontsize) {
    lastfontsize = size;
    stage.style.fontSize = `${size}px`;
  }
}

export function showtext(text, forcesingle) {
  const words = text ? text.split(/\s+/).filter(Boolean) : [];
  let issingle = words.length <= 1;
  if (forcesingle !== null && forcesingle !== undefined) {
    issingle = forcesingle;
  }

  if (text === lasttext && issingle === lastsingle) return;

  const size = findbestfontsize(text, issingle);
  stage.classList.toggle('single', issingle);
  if (size !== null) {
    lasttext = text;
    lastsingle = issingle;
    lastfontsize = size;
    stage.style.fontSize = `${size}px`;
    stage.textContent = text;
  } else if (!text) {
    lasttext = '';
    lastsingle = issingle;
    stage.textContent = '';
  }
}

export function togglestyle() {
  const nextstyle = body.dataset.style === 'brat' ? 'outline' : 'brat';
  body.dataset.style = nextstyle;
  stylelabel.textContent = nextstyle;
  refittext();
}

export function togglehud() {
  if (body.dataset.hud === 'shown') {
    body.dataset.hud = 'hidden';
  } else {
    body.dataset.hud = 'shown';
  }
}
