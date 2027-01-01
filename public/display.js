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
let resizeframe = null;

const cjktokenregex = /[\u3040-\u30ff\u3400-\u9fff\uff65-\uff9f]/;

// hidden copy of stage used to find the right font size without flickering the screen
const measure = document.createElement('div');
measure.className = 'stage stage-measure';
measure.style.overflowWrap = 'normal';
measure.setAttribute('aria-hidden', 'true');
document.body.appendChild(measure);
stage.style.overflowWrap = 'normal';

function renderwords(target, text) {
  target.textContent = '';
  if (!text) return;
  const words = text.split(/\s+/).filter(Boolean);
  for (let i = 0; i < words.length; i += 1) {
    if (i > 0) {
      target.appendChild(document.createTextNode(' '));
    }
    const word = words[i];
    // keep non-cjk words unbreakable (including hyphenated words like empty-handed)
    if (!cjktokenregex.test(word)) {
      const span = document.createElement('span');
      span.className = 'word';
      span.textContent = word;
      target.appendChild(span);
    } else {
      target.appendChild(document.createTextNode(word));
    }
  }
}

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

function getcontentbox() {
  const rect = box.getBoundingClientRect();
  const styles = getComputedStyle(box);
  const padh = (parseFloat(styles.paddingLeft) || 0) + (parseFloat(styles.paddingRight) || 0);
  const padv = (parseFloat(styles.paddingTop) || 0) + (parseFloat(styles.paddingBottom) || 0);
  // floor avoids 0.5px rounding allowing measure to fit when stage wraps
  return {
    w: Math.floor(rect.width - padh),
    h: Math.floor(rect.height - padv),
  };
}

function findbestfontsize(text, issingleword) {
  if (!text) return null;
  const content = getcontentbox();
  if (content.w <= 0 || content.h <= 0) return null;

  const isoutline = body.dataset.style === 'outline';
  // leave room for outer stroke/blur bleed so large letters don't clip
  const bleed = isoutline ? 12 : 4;
  const maxw = Math.max(0, content.w - bleed);
  const maxh = Math.max(0, content.h - bleed);
  if (maxw <= 0 || maxh <= 0) return null;

  measure.classList.toggle('single', issingleword);
  measure.style.width = `${maxw}px`;
  renderwords(measure, text);

  let minsize = 10;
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

export function schedulerefit() {
  if (resizeframe !== null) return;
  resizeframe = requestAnimationFrame(() => {
    resizeframe = null;
    refittext();
  });
}

export function showtext(rawtext, forcesingle) {
  const text = rawtext && rawtext.trim() ? rawtext : '';
  const words = text ? text.split(/\s+/).filter(Boolean) : [];
  let issingle = words.length <= 1;
  if (forcesingle !== null && forcesingle !== undefined) {
    issingle = forcesingle;
  }

  if (text === lasttext && issingle === lastsingle) return;

  if (!text) {
    lasttext = '';
    lastsingle = issingle;
    stage.classList.toggle('single', issingle);
    stage.textContent = '';
    return;
  }

  const size = findbestfontsize(text, issingle);
  if (size !== null) {
    lasttext = text;
    lastsingle = issingle;
    lastfontsize = size;
    stage.classList.toggle('single', issingle);
    stage.style.fontSize = `${size}px`;
    renderwords(stage, text);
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
