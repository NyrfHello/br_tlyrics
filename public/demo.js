import { demoparagraphs } from './constants.js';

let paraindex = 0;
let wordindex = 0;
let playing = true;
let timerid = null;
let timerendat = 0;
let remainingms = 0;
let currentwords = [];
let callbacks = null;

function getworddelay(word) {
  const delay = 150 + word.length * 32;
  return Math.min(460, Math.max(200, delay));
}

export function stopdemo() {
  if (timerid !== null) {
    clearTimeout(timerid);
    timerid = null;
  }
}

function shownextword() {
  stopdemo();
  if (!playing || !callbacks || !callbacks.isactive()) return;

  if (wordindex < currentwords.length) {
    const word = currentwords[wordindex];
    wordindex += 1;
    callbacks.ontext(currentwords.slice(0, wordindex).join(' '));

    let waitms = getworddelay(word);
    if (wordindex === currentwords.length) {
      waitms += 1300;
    }
    remainingms = waitms;
    timerendat = performance.now() + waitms;
    timerid = setTimeout(shownextword, waitms);
    return;
  }

  paraindex = (paraindex + 1) % demoparagraphs.length;
  startdemoparagraph();
}

export function initdemo(options) {
  callbacks = options;
}

export function setdemoplaying(nextplaying) {
  playing = Boolean(nextplaying);
}

export function startdemoparagraph() {
  stopdemo();
  if (!callbacks) return;

  callbacks.onparagraph(`demo::${paraindex}`);
  currentwords = demoparagraphs[paraindex].split(/\s+/).filter(Boolean);
  wordindex = 0;
  remainingms = 0;

  if (playing) {
    shownextword();
  } else {
    wordindex = currentwords.length > 0 ? 1 : 0;
    callbacks.ontext(currentwords.slice(0, wordindex).join(' '));
  }
}

export function toggledemoplay() {
  playing = !playing;
  if (playing) {
    if (remainingms > 0) {
      timerendat = performance.now() + remainingms;
      timerid = setTimeout(shownextword, remainingms);
    } else {
      shownextword();
    }
  } else {
    if (timerid !== null) {
      remainingms = Math.max(0, timerendat - performance.now());
    }
    stopdemo();
  }
}

export function jumpdemoparagraph(delta) {
  paraindex = (paraindex + delta + demoparagraphs.length) % demoparagraphs.length;
  startdemoparagraph();
}
