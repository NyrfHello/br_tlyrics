import { BG_COLORS, WHITE_INDEX, BLACK_INDEX, IDLE_MODES } from './constants.js';
import { applyBackground, setHudMeta, refitText, showText, toggleStyle, toggleHud } from './display.js';
import { initDemo, startDemoParagraph, stopDemo, toggleDemoPlay, jumpDemoParagraph } from './demo.js';
import { hasLivePlayer, getCurrentTrackId, getLiveDisplay, pollLiveState } from './live.js';

const OFFSET_STORAGE_KEY = 'bratlyrics.offsets.v1';

let bgIndex = WHITE_INDEX;
let autoBw = false;
let idleModeIndex = 0;
let forceDemo = false;
let lastLyricBlockKey = null;
let wasUsingDemo = true;
let syncOffsets = loadSyncOffsets();

function loadSyncOffsets() {
  try {
    const raw = localStorage.getItem(OFFSET_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (parsed && typeof parsed === 'object') return parsed;
  } catch (err) {
    console.warn('Could not read saved sync offsets:', err.message);
  }
  return {};
}

function getCurrentOffset() {
  const trackId = getCurrentTrackId();
  if (!trackId || !Object.hasOwn(syncOffsets, trackId)) {
    return 0;
  }
  return Number(syncOffsets[trackId]) || 0;
}

function changeSyncOffset(deltaMs) {
  const trackId = getCurrentTrackId();
  if (!trackId) return;

  let nextOffset = getCurrentOffset() + deltaMs;
  if (deltaMs === 0) {
    nextOffset = 0;
  }

  if (nextOffset === 0) {
    delete syncOffsets[trackId];
  } else {
    syncOffsets[trackId] = nextOffset;
  }

  try {
    localStorage.setItem(OFFSET_STORAGE_KEY, JSON.stringify(syncOffsets));
  } catch (err) {
    console.warn('Could not save sync offsets:', err.message);
  }
}

function isUsingDemo() {
  return forceDemo || !hasLivePlayer();
}

function swapWhiteBlack() {
  if (BG_COLORS[bgIndex].name === 'white') {
    bgIndex = BLACK_INDEX;
  } else {
    bgIndex = WHITE_INDEX;
  }
  applyBackground(bgIndex, autoBw);
}

// When auto b/w mode is on, swap white/black whenever a new lyric block starts
function checkAutoBwSwap(blockKey) {
  if (!blockKey || blockKey === lastLyricBlockKey) return;
  const hadPrevious = lastLyricBlockKey !== null;
  lastLyricBlockKey = blockKey;
  if (autoBw && hadPrevious) {
    swapWhiteBlack();
  }
}

function updateLoop(now) {
  if (!isUsingDemo()) {
    const display = getLiveDisplay(now, IDLE_MODES[idleModeIndex], getCurrentOffset());
    if (display) {
      setHudMeta(display.source, display.hudTrack);
      checkAutoBwSwap(display.blockKey);
      showText(display.text, display.single);
    }
  }
  requestAnimationFrame(updateLoop);
}

function handlePollUpdate() {
  const usingDemoNow = isUsingDemo();
  if (!usingDemoNow) {
    stopDemo();
  } else if (!wasUsingDemo) {
    setHudMeta('demo', '');
    startDemoParagraph();
  } else {
    setHudMeta('demo', forceDemo ? '' : 'no player running');
  }
  wasUsingDemo = usingDemoNow;
}

function handlePollOffline() {
  if (isUsingDemo()) {
    setHudMeta('demo', 'server offline');
  }
}

function toggleFullscreen() {
  if (!document.fullscreenElement) {
    document.documentElement.requestFullscreen({ navigationUI: 'hide' }).catch((err) => {
      console.warn('Fullscreen failed:', err.message);
    });
  } else {
    document.exitFullscreen().catch((err) => {
      console.warn('Exit fullscreen failed:', err.message);
    });
  }
}

function handleKeyDown(event) {
  if (event.metaKey || event.ctrlKey || event.altKey) return;

  const target = event.target;
  if (
    target instanceof HTMLElement &&
    (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable)
  ) {
    return;
  }

  const key = event.key.toLowerCase();

  if (key === 'z') {
    if (event.repeat) return;
    autoBw = false;
    bgIndex = (bgIndex + 1) % BG_COLORS.length;
    applyBackground(bgIndex, autoBw);
  } else if (event.key === 'Backspace') {
    event.preventDefault();
    if (event.repeat) return;
    autoBw = !autoBw;
    const colorName = BG_COLORS[bgIndex].name;
    if (autoBw && colorName !== 'white' && colorName !== 'black') {
      bgIndex = WHITE_INDEX;
    }
    applyBackground(bgIndex, autoBw);
  } else if (key === 's') {
    if (event.repeat) return;
    toggleStyle();
  } else if (key === 't') {
    if (event.repeat) return;
    idleModeIndex = (idleModeIndex + 1) % IDLE_MODES.length;
  } else if (key === 'f') {
    event.preventDefault();
    if (event.repeat) return;
    toggleFullscreen();
  } else if (key === 'd') {
    if (event.repeat) return;
    forceDemo = !forceDemo;
    handlePollUpdate();
  } else if (key === 'h') {
    if (event.repeat) return;
    toggleHud();
  } else if (event.key === '[') {
    changeSyncOffset(-100);
  } else if (event.key === ']') {
    changeSyncOffset(100);
  } else if (event.key === '\\') {
    changeSyncOffset(0);
  } else if (isUsingDemo()) {
    if (event.code === 'Space') {
      event.preventDefault();
      if (event.repeat) return;
      toggleDemoPlay();
    } else if (event.key === 'ArrowRight') {
      jumpDemoParagraph(1);
    } else if (event.key === 'ArrowLeft') {
      jumpDemoParagraph(-1);
    } else if (key === 'r') {
      startDemoParagraph();
    }
  }
}

initDemo({
  isActive: isUsingDemo,
  onText: (text) => showText(text, null),
  onParagraph: checkAutoBwSwap,
});

document.addEventListener('keydown', handleKeyDown);
window.addEventListener('resize', refitText);
document.addEventListener('fullscreenchange', refitText);
if (document.fonts && document.fonts.ready) {
  document.fonts.ready.then(refitText);
}

applyBackground(bgIndex, autoBw);
setHudMeta('demo', 'connecting');
startDemoParagraph();
pollLiveState(handlePollUpdate, handlePollOffline);
setInterval(() => pollLiveState(handlePollUpdate, handlePollOffline), 200);
requestAnimationFrame(updateLoop);
