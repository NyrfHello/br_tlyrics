import { DEMO_PARAGRAPHS } from './constants.js';

let paraIndex = 0;
let wordIndex = 0;
let playing = true;
let timerId = null;
let currentWords = [];
let callbacks = null;

function getWordDelay(word) {
  const delay = 150 + word.length * 32;
  return Math.min(460, Math.max(200, delay));
}

export function stopDemo() {
  if (timerId !== null) {
    clearTimeout(timerId);
    timerId = null;
  }
}

function showNextWord() {
  stopDemo();
  if (!playing || !callbacks || !callbacks.isActive()) return;

  if (wordIndex < currentWords.length) {
    const word = currentWords[wordIndex];
    wordIndex += 1;
    callbacks.onText(currentWords.slice(0, wordIndex).join(' '));

    let waitMs = getWordDelay(word);
    if (wordIndex === currentWords.length) {
      waitMs += 1300;
    }
    timerId = setTimeout(showNextWord, waitMs);
    return;
  }

  paraIndex = (paraIndex + 1) % DEMO_PARAGRAPHS.length;
  startDemoParagraph();
}

export function initDemo(options) {
  callbacks = options;
}

export function startDemoParagraph() {
  stopDemo();
  if (!callbacks) return;

  callbacks.onParagraph(`demo::${paraIndex}`);
  currentWords = DEMO_PARAGRAPHS[paraIndex].split(/\s+/).filter(Boolean);
  wordIndex = 0;

  if (playing) {
    showNextWord();
  } else {
    wordIndex = currentWords.length > 0 ? 1 : 0;
    callbacks.onText(currentWords.slice(0, wordIndex).join(' '));
  }
}

export function toggleDemoPlay() {
  playing = !playing;
  if (playing) {
    showNextWord();
  } else {
    stopDemo();
  }
}

export function jumpDemoParagraph(delta) {
  paraIndex = (paraIndex + delta + DEMO_PARAGRAPHS.length) % DEMO_PARAGRAPHS.length;
  startDemoParagraph();
}
