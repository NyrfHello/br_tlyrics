import { bgcolors, whiteindex, blackindex, idlemodes, textmodes } from './constants.js';
import { applybackground, sethudmeta, schedulerefit, refittext, showtext, togglestyle, togglehud } from './display.js';
import { initdemo, setdemoplaying, startdemoparagraph, stopdemo, toggledemoplay, jumpdemoparagraph } from './demo.js';
import { hasliveplayer, isserveroffline, getcurrenttrackid, getlivedisplay, polllivestate, sendplayercontrol } from './live.js';

const offsetstoragekey = 'bratlyrics.offsets.v1';
const maxoffsetms = 30000;
const maxsavedoffsets = 200;
const hudidledelayms = 3000;
const pollintervalms = 200;
const seekthrottlems = 250;

let bgindex = whiteindex;
let autobw = false;
let idlemodeindex = 0;
let textmodeindex = 0;
let forcedemo = false;
let lastlyricblockkey = null;
let wasusingdemo = true;
let hudbeforefullscreen = 'shown';
let hudmanualbeforefullscreen = false;
let hudmanuallyhidden = false;
let hudidletimer = null;
let pollinterval = null;
let lastseekat = 0;
let syncoffsets = loadsyncoffsets();

function clampoffset(value) {
  const num = Number(value);
  if (!Number.isFinite(num)) return 0;
  return Math.max(-maxoffsetms, Math.min(maxoffsetms, Math.round(num)));
}

function loadsyncoffsets() {
  const clean = Object.create(null);
  try {
    const raw = localStorage.getItem(offsetstoragekey);
    if (!raw) return clean;
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return clean;
    const keys = Object.keys(parsed);
    const start = Math.max(0, keys.length - maxsavedoffsets);
    for (let i = start; i < keys.length; i += 1) {
      const k = keys[i];
      if (!k || k === '__proto__') continue;
      const clamped = clampoffset(parsed[k]);
      if (clamped !== 0) {
        clean[k] = clamped;
      }
    }
  } catch (err) {
    console.warn('could not read saved sync offsets:', err.message);
  }
  return clean;
}

function getcurrentoffset() {
  const trackid = getcurrenttrackid();
  if (!trackid || !Object.hasOwn(syncoffsets, trackid)) {
    return 0;
  }
  return clampoffset(syncoffsets[trackid]);
}

function changesyncoffset(deltams) {
  const trackid = getcurrenttrackid();
  if (!trackid) return;

  let nextoffset = clampoffset(getcurrentoffset() + deltams);
  if (deltams === 0) {
    nextoffset = 0;
  }

  if (nextoffset === 0) {
    delete syncoffsets[trackid];
  } else {
    const keys = Object.keys(syncoffsets);
    if (!Object.hasOwn(syncoffsets, trackid) && keys.length >= maxsavedoffsets) {
      delete syncoffsets[keys[0]];
    }
    syncoffsets[trackid] = nextoffset;
  }

  try {
    localStorage.setItem(offsetstoragekey, JSON.stringify(syncoffsets));
  } catch (err) {
    console.warn('could not save sync offsets:', err.message);
  }
}

function isusingdemo() {
  return forcedemo || !hasliveplayer();
}

function activepollmode() {
  // avoid triggering live translation/romaji api calls while demo mode is covering the screen
  return forcedemo ? 'normal' : textmodes[textmodeindex];
}

function swapwhiteblack() {
  if (bgcolors[bgindex].name === 'white') {
    bgindex = blackindex;
  } else {
    bgindex = whiteindex;
  }
  applybackground(bgindex, autobw);
}

// when auto b/w mode is on, swap white/black whenever a new lyric block starts
function checkautobwswap(blockkey) {
  if (!blockkey || blockkey === lastlyricblockkey) return;
  const hadprevious = lastlyricblockkey !== null;
  lastlyricblockkey = blockkey;
  if (autobw && hadprevious) {
    swapwhiteblack();
  }
}

function updateloop() {
  try {
    if (!isusingdemo()) {
      const display = getlivedisplay(performance.now(), idlemodes[idlemodeindex], getcurrentoffset());
      if (display) {
        sethudmeta(display.source, display.hudtrack);
        checkautobwswap(display.blockkey);
        showtext(display.text, display.single);
      }
    }
  } catch (err) {
    console.warn('render loop error:', err.message);
  }
  requestAnimationFrame(updateloop);
}

function handlepollupdate() {
  const usingdemonow = isusingdemo();
  if (usingdemonow !== wasusingdemo) {
    lastlyricblockkey = null;
  }
  if (!usingdemonow) {
    stopdemo();
  } else if (!wasusingdemo) {
    setdemoplaying(true);
    sethudmeta('demo', forcedemo ? '' : 'no player running');
    startdemoparagraph();
  } else {
    sethudmeta('demo', forcedemo ? '' : 'no player running');
  }
  wasusingdemo = usingdemonow;
}

function handlepolloffline() {
  if (isusingdemo() && isserveroffline()) {
    sethudmeta('demo', 'server offline');
  }
}

function togglefullscreen() {
  if (!document.fullscreenElement) {
    document.documentElement.requestFullscreen({ navigationUI: 'hide' }).catch((err) => {
      console.warn('fullscreen failed:', err.message);
    });
  } else {
    document.exitFullscreen().catch((err) => {
      console.warn('exit fullscreen failed:', err.message);
    });
  }
}

function clearhudtimer() {
  if (hudidletimer !== null) {
    clearTimeout(hudidletimer);
    hudidletimer = null;
  }
}

function schedulehudhide() {
  clearhudtimer();
  if (document.fullscreenElement || hudmanuallyhidden) return;
  hudidletimer = setTimeout(() => {
    hudidletimer = null;
    if (!document.fullscreenElement && !hudmanuallyhidden) {
      document.body.dataset.hud = 'hidden';
    }
  }, hudidledelayms);
}

function revealhud() {
  if (document.fullscreenElement || hudmanuallyhidden) return;
  document.body.dataset.hud = 'shown';
  schedulehudhide();
}

function handlefullscreenchange() {
  if (document.fullscreenElement) {
    clearhudtimer();
    hudbeforefullscreen = document.body.dataset.hud || 'shown';
    hudmanualbeforefullscreen = hudmanuallyhidden;
    document.body.dataset.hud = 'hidden';
  } else {
    document.body.dataset.hud = hudbeforefullscreen;
    hudmanuallyhidden = hudmanualbeforefullscreen;
    if (hudbeforefullscreen === 'shown' && !hudmanuallyhidden) {
      schedulehudhide();
    }
  }
  refittext();
}

function sendthrottledseek(action) {
  const now = performance.now();
  if (now - lastseekat < seekthrottlems) return;
  lastseekat = now;
  sendplayercontrol(action, activepollmode(), handlepollupdate, handlepolloffline);
}

function handlekeydown(event) {
  if (event.metaKey || event.ctrlKey || event.altKey) return;

  const target = event.target;
  if (
    target instanceof HTMLElement &&
    (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable)
  ) {
    return;
  }

  const key = event.key.toLowerCase();
  let handled = true;

  if (key === 'z') {
    if (event.repeat) return;
    autobw = false;
    if (event.shiftKey) {
      bgindex = (bgindex - 1 + bgcolors.length) % bgcolors.length;
    } else {
      bgindex = (bgindex + 1) % bgcolors.length;
    }
    applybackground(bgindex, autobw);
  } else if (event.key === 'Backspace') {
    event.preventDefault();
    if (event.repeat) return;
    autobw = !autobw;
    const colorname = bgcolors[bgindex].name;
    if (autobw && colorname !== 'white' && colorname !== 'black') {
      bgindex = whiteindex;
    }
    applybackground(bgindex, autobw);
  } else if (key === 's') {
    if (event.repeat) return;
    togglestyle();
  } else if (key === 't') {
    if (event.repeat) return;
    idlemodeindex = (idlemodeindex + 1) % idlemodes.length;
  } else if (key === 'l') {
    if (event.repeat) return;
    if (isusingdemo()) return;
    textmodeindex = (textmodeindex + 1) % textmodes.length;
    lastlyricblockkey = null;
    polllivestate(activepollmode(), handlepollupdate, handlepolloffline);
  } else if (key === 'f') {
    event.preventDefault();
    if (event.repeat) return;
    togglefullscreen();
    handled = false;
  } else if (key === 'd') {
    if (event.repeat) return;
    forcedemo = !forcedemo;
    handlepollupdate();
    if (!forcedemo) {
      polllivestate(activepollmode(), handlepollupdate, handlepolloffline);
    }
  } else if (key === 'h') {
    if (event.repeat) return;
    togglehud();
    hudmanuallyhidden = document.body.dataset.hud === 'hidden';
    if (hudmanuallyhidden) {
      clearhudtimer();
    } else {
      schedulehudhide();
    }
    handled = false;
  } else if (!isusingdemo() && (event.code === 'BracketLeft' || key === '[')) {
    changesyncoffset(event.shiftKey ? -25 : -100);
  } else if (!isusingdemo() && (event.code === 'BracketRight' || key === ']')) {
    changesyncoffset(event.shiftKey ? 25 : 100);
  } else if (!isusingdemo() && key === '\\') {
    changesyncoffset(0);
  } else if (isusingdemo()) {
    if (event.code === 'Space') {
      event.preventDefault();
      if (event.repeat) return;
      toggledemoplay();
    } else if (event.key === 'ArrowRight') {
      event.preventDefault();
      jumpdemoparagraph(1);
    } else if (event.key === 'ArrowLeft') {
      event.preventDefault();
      jumpdemoparagraph(-1);
    } else if (key === 'r') {
      if (event.repeat) return;
      startdemoparagraph();
    } else {
      handled = false;
    }
  } else if (event.code === 'Space') {
    event.preventDefault();
    if (event.repeat) return;
    sendplayercontrol('toggle', activepollmode(), handlepollupdate, handlepolloffline);
  } else if (event.key === 'ArrowRight') {
    event.preventDefault();
    sendthrottledseek('forward');
  } else if (event.key === 'ArrowLeft') {
    event.preventDefault();
    sendthrottledseek('back');
  } else if (key === 'n') {
    if (event.repeat) return;
    sendplayercontrol('next', activepollmode(), handlepollupdate, handlepolloffline);
  } else if (key === 'p') {
    if (event.repeat) return;
    sendplayercontrol('prev', activepollmode(), handlepollupdate, handlepolloffline);
  } else {
    handled = false;
  }

  if (handled) {
    revealhud();
  }
}

function startpolling() {
  if (pollinterval !== null) return;
  pollinterval = setInterval(() => {
    polllivestate(activepollmode(), handlepollupdate, handlepolloffline);
  }, pollintervalms);
}

function stoppolling() {
  if (pollinterval !== null) {
    clearInterval(pollinterval);
    pollinterval = null;
  }
}

function handlevisibilitychange() {
  if (document.hidden) {
    stoppolling();
  } else {
    polllivestate(activepollmode(), handlepollupdate, handlepolloffline);
    startpolling();
  }
}

initdemo({
  isactive: isusingdemo,
  ontext: (text) => showtext(text, null),
  onparagraph: checkautobwswap,
});

document.addEventListener('keydown', handlekeydown);
document.addEventListener('mousemove', revealhud);
document.addEventListener('pointerdown', revealhud);
document.addEventListener('visibilitychange', handlevisibilitychange);
window.addEventListener('resize', schedulerefit);
document.addEventListener('fullscreenchange', handlefullscreenchange);
if (document.fonts && document.fonts.ready) {
  document.fonts.ready.then(refittext);
}

applybackground(bgindex, autobw);
sethudmeta('demo', 'connecting');
schedulehudhide();
startdemoparagraph();
polllivestate(activepollmode(), handlepollupdate, handlepolloffline);
startpolling();
requestAnimationFrame(updateloop);
