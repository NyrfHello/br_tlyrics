import { bgcolors, whiteindex, blackindex, idlemodes, textmodes } from './constants.js';
import { applybackground, sethudmeta, refittext, showtext, togglestyle, togglehud } from './display.js';
import { initdemo, startdemoparagraph, stopdemo, toggledemoplay, jumpdemoparagraph } from './demo.js';
import { hasliveplayer, isserveroffline, getcurrenttrackid, getlivedisplay, polllivestate, sendplayercontrol } from './live.js';

const offsetstoragekey = 'bratlyrics.offsets.v1';
const maxoffsetms = 30000;
const hudidledelayms = 3000;

let bgindex = whiteindex;
let autobw = false;
let idlemodeindex = 0;
let textmodeindex = 0;
let forcedemo = false;
let lastlyricblockkey = null;
let wasusingdemo = true;
let hudbeforefullscreen = 'shown';
let hudmanuallyhidden = false;
let hudidletimer = null;
let syncoffsets = loadsyncoffsets();

function loadsyncoffsets() {
  try {
    const raw = localStorage.getItem(offsetstoragekey);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (parsed && typeof parsed === 'object') return parsed;
  } catch (err) {
    console.warn('could not read saved sync offsets:', err.message);
  }
  return {};
}

function getcurrentoffset() {
  const trackid = getcurrenttrackid();
  if (!trackid || !Object.hasOwn(syncoffsets, trackid)) {
    return 0;
  }
  return Number(syncoffsets[trackid]) || 0;
}

function changesyncoffset(deltams) {
  const trackid = getcurrenttrackid();
  if (!trackid) return;

  let nextoffset = Math.max(-maxoffsetms, Math.min(maxoffsetms, getcurrentoffset() + deltams));
  if (deltams === 0) {
    nextoffset = 0;
  }

  if (nextoffset === 0) {
    delete syncoffsets[trackid];
  } else {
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
  if (!isusingdemo()) {
    const display = getlivedisplay(performance.now(), idlemodes[idlemodeindex], getcurrentoffset());
    if (display) {
      sethudmeta(display.source, display.hudtrack);
      checkautobwswap(display.blockkey);
      showtext(display.text, display.single);
    }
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
    sethudmeta('demo', forcedemo ? '' : 'no player running');
    startdemoparagraph();
  } else {
    sethudmeta('demo', forcedemo ? '' : 'no player running');
  }
  wasusingdemo = usingdemonow;
}

function handlepolloffline() {
  if (isusingdemo()) {
    sethudmeta('demo', 'server offline');
  } else if (isserveroffline()) {
    sethudmeta('offline', '');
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
    document.body.dataset.hud = 'hidden';
  } else {
    document.body.dataset.hud = hudbeforefullscreen;
    if (hudbeforefullscreen === 'shown' && !hudmanuallyhidden) {
      schedulehudhide();
    }
  }
  refittext();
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
  if (key !== 'h' && key !== 'f') {
    revealhud();
  }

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
    textmodeindex = (textmodeindex + 1) % textmodes.length;
    lastlyricblockkey = null;
    if (!forcedemo) {
      polllivestate(textmodes[textmodeindex], handlepollupdate, handlepolloffline);
    }
  } else if (key === 'f') {
    event.preventDefault();
    if (event.repeat) return;
    togglefullscreen();
  } else if (key === 'd') {
    if (event.repeat) return;
    forcedemo = !forcedemo;
    handlepollupdate();
  } else if (key === 'h') {
    if (event.repeat) return;
    togglehud();
    hudmanuallyhidden = document.body.dataset.hud === 'hidden';
    if (hudmanuallyhidden) {
      clearhudtimer();
    } else {
      schedulehudhide();
    }
  } else if (event.code === 'BracketLeft' || key === '[') {
    changesyncoffset(event.shiftKey ? -25 : -100);
  } else if (event.code === 'BracketRight' || key === ']') {
    changesyncoffset(event.shiftKey ? 25 : 100);
  } else if (key === '\\') {
    changesyncoffset(0);
  } else if (isusingdemo()) {
    if (event.code === 'Space') {
      event.preventDefault();
      if (event.repeat) return;
      toggledemoplay();
    } else if (event.key === 'ArrowRight') {
      jumpdemoparagraph(1);
    } else if (event.key === 'ArrowLeft') {
      jumpdemoparagraph(-1);
    } else if (key === 'r') {
      startdemoparagraph();
    }
  } else {
    if (event.code === 'Space') {
      event.preventDefault();
      if (event.repeat) return;
      sendplayercontrol('toggle', textmodes[textmodeindex], handlepollupdate, handlepolloffline);
    } else if (event.key === 'ArrowRight') {
      event.preventDefault();
      sendplayercontrol('forward', textmodes[textmodeindex], handlepollupdate, handlepolloffline);
    } else if (event.key === 'ArrowLeft') {
      event.preventDefault();
      sendplayercontrol('back', textmodes[textmodeindex], handlepollupdate, handlepolloffline);
    } else if (key === 'n') {
      if (event.repeat) return;
      sendplayercontrol('next', textmodes[textmodeindex], handlepollupdate, handlepolloffline);
    } else if (key === 'p') {
      if (event.repeat) return;
      sendplayercontrol('prev', textmodes[textmodeindex], handlepollupdate, handlepolloffline);
    }
  }
}

initdemo({
  isactive: isusingdemo,
  ontext: (text) => showtext(text, null),
  onparagraph: checkautobwswap,
});

document.addEventListener('keydown', handlekeydown);
document.addEventListener('mousemove', revealhud);
window.addEventListener('resize', refittext);
document.addEventListener('fullscreenchange', handlefullscreenchange);
if (document.fonts && document.fonts.ready) {
  document.fonts.ready.then(refittext);
}

applybackground(bgindex, autobw);
sethudmeta('demo', 'connecting');
schedulehudhide();
startdemoparagraph();
polllivestate(textmodes[textmodeindex], handlepollupdate, handlepolloffline);
setInterval(() => polllivestate(textmodes[textmodeindex], handlepollupdate, handlepolloffline), 200);
requestAnimationFrame(updateloop);
