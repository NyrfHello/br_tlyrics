import { BG_COLORS } from './constants.js';

const root = document.documentElement;
const body = document.body;
const box = document.getElementById('brat-box');
const stage = document.getElementById('stage');
const colorLabel = document.getElementById('color-label');
const styleLabel = document.getElementById('style-label');
const sourceLabel = document.getElementById('source-label');
const trackSep = document.getElementById('track-sep');
const trackLabel = document.getElementById('track-label');

// Remember last drawn values so we don't redo DOM work every frame
let lastText = null;
let lastSingle = null;
let lastFontSize = null;
let lastHudSource = null;
let lastHudTrack = null;

// Hidden copy of stage used to find the right font size without flickering the screen
const measure = document.createElement('div');
measure.className = 'stage stage-measure';
measure.setAttribute('aria-hidden', 'true');
document.body.appendChild(measure);

export function applyBackground(index, autoBw) {
  const theme = BG_COLORS[index];
  root.style.setProperty('--bg', theme.bg);
  root.style.setProperty('--ink', theme.ink);
  root.style.setProperty('--outline', theme.outline);
  root.style.setProperty('--hud-bg', theme.hudBg);
  root.style.setProperty('--hud-ink', theme.hudInk);

  if (autoBw) {
    colorLabel.textContent = `${theme.name} · auto b/w`;
  } else {
    colorLabel.textContent = `${theme.name} (${index + 1}/${BG_COLORS.length})`;
  }
}

export function setHudMeta(source, trackText) {
  if (source === lastHudSource && trackText === lastHudTrack) return;
  lastHudSource = source;
  lastHudTrack = trackText;
  sourceLabel.textContent = source;

  if (trackText) {
    trackSep.hidden = false;
    trackLabel.hidden = false;
    trackLabel.textContent = trackText;
  } else {
    trackSep.hidden = true;
    trackLabel.hidden = true;
    trackLabel.textContent = '';
  }
}

function findBestFontSize(text, isSingleWord) {
  if (!text) return null;
  const padding = 40;
  const maxW = box.clientWidth - padding;
  const maxH = box.clientHeight - padding;
  if (maxW <= 0 || maxH <= 0) return null;

  measure.classList.toggle('single', isSingleWord);
  measure.style.width = `${maxW}px`;
  if (body.dataset.style === 'outline') {
    measure.style.webkitTextStroke = '0.12em var(--outline)';
  } else {
    measure.style.webkitTextStroke = '';
  }
  measure.textContent = text;

  let minSize = 18;
  let maxSize = Math.max(minSize, Math.floor(maxW * 0.36));
  let bestSize = minSize;

  while (minSize <= maxSize) {
    const mid = Math.floor((minSize + maxSize) / 2);
    measure.style.fontSize = `${mid}px`;
    if (measure.scrollHeight <= maxH && measure.scrollWidth <= maxW) {
      bestSize = mid;
      minSize = mid + 1;
    } else {
      maxSize = mid - 1;
    }
  }

  return bestSize;
}

export function refitText() {
  if (!lastText) return;
  const size = findBestFontSize(lastText, lastSingle);
  if (size !== null && size !== lastFontSize) {
    lastFontSize = size;
    stage.style.fontSize = `${size}px`;
  }
}

export function showText(text, forceSingle) {
  const words = text ? text.split(/\s+/).filter(Boolean) : [];
  let isSingle = words.length <= 1;
  if (forceSingle !== null && forceSingle !== undefined) {
    isSingle = forceSingle;
  }

  if (text === lastText && isSingle === lastSingle) return;

  const size = findBestFontSize(text, isSingle);
  lastText = text;
  lastSingle = isSingle;
  stage.classList.toggle('single', isSingle);
  if (size !== null) {
    lastFontSize = size;
    stage.style.fontSize = `${size}px`;
  }
  stage.textContent = text;
}

export function toggleStyle() {
  const nextStyle = body.dataset.style === 'brat' ? 'outline' : 'brat';
  body.dataset.style = nextStyle;
  styleLabel.textContent = nextStyle;
  refitText();
}

export function toggleHud() {
  if (body.dataset.hud === 'shown') {
    body.dataset.hud = 'hidden';
  } else {
    body.dataset.hud = 'shown';
  }
}
