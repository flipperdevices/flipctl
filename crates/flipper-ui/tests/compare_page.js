// Runs the comparison page's own script with a mocked DOM and mocked HTTP
// responses. Invoked by the Rust test in tests/remote.rs; node is not otherwise a
// build dependency.

'use strict';

const fs = require('node:fs');
const vm = require('node:vm');
const assert = require('node:assert/strict');

const W = 256, H = 144;

const pagePath = process.argv[2];
if (!pagePath) throw new Error('usage: node compare_page.js <compare.html>');
const html = fs.readFileSync(pagePath, 'utf8');

const inline = html.match(/<script>\n([\s\S]*?)<\/script>/);
assert.ok(inline, 'compare.html has an inline script');
const script = inline[1];

function frame(value) {
  return new Uint8Array(W * H).fill(value);
}

function rgbaOf(grey) {
  const rgba = new Uint8ClampedArray(W * H * 4);
  for (let i = 0, j = 0; i < W * H; i++, j += 4) {
    rgba[j] = grey[i];
    rgba[j + 1] = grey[i];
    rgba[j + 2] = grey[i];
    rgba[j + 3] = 255;
  }
  return rgba;
}

function makeElement(id) {
  const classes = new Set();
  const el = {
    id,
    textContent: '',
    value: '',
    hidden: false,
    checked: false,
    width: 0,
    height: 0,
    style: {},
    frame: null,
    drawnFrames: [],
    overData: null,
    classList: {
      toggle(name, on) {
        const want = on === undefined ? !classes.has(name) : !!on;
        if (want) classes.add(name); else classes.delete(name);
        return want;
      },
      add(name) { classes.add(name); },
      remove(name) { classes.delete(name); },
      contains(name) { return classes.has(name); },
    },
    addEventListener() {},
    querySelectorAll() { return []; },
    appendChild() {},
  };
  let ctx = null;
  el.getContext = () => {
    if (ctx) return ctx;
    ctx = {
      createImageData(w, h) {
        return { data: new Uint8ClampedArray(w * h * 4), width: w, height: h };
      },
      putImageData(img) {
        el.overData = new Uint8Array(img.data);
      },
      drawImage(bmp) {
        el.frame = bmp.frame;
        el.drawnFrames.push(bmp.frame);
      },
      getImageData() {
        return { data: rgbaOf(el.frame) };
      },
    };
    return ctx;
  };
  return el;
}

const elements = new Map();
const element = id => {
  if (!elements.has(id)) elements.set(id, makeElement(id));
  return elements.get(id);
};
element('mode').value = 'diff';
element('mix').value = '50';
element('scale').value = '3';
// The hint carries the hidden attribute in the page's markup.
element('peerStale').hidden = /id="peerStale"[^>]*\bhidden\b/.test(html);

const document = {
  getElementById: element,
  createElement: tag => makeElement(tag),
  querySelectorAll() { return []; },
  body: makeElement('body'),
  head: makeElement('head'),
};

// Each fetch('peer.png') parks here until the test answers it.
const peerRequests = [];
let onStreamFrame = null;

const sandbox = {
  document,
  requestAnimationFrame: fn => fn(),
  setInterval: () => 0,
  addEventListener() {},
  GreyBlitter: class {
    constructor() { this.drawn = []; }
    draw(grey) { this.drawn.push(grey); }
  },
  flipperCoalesce: fn => fn,
  flipperWireInput() {},
  flipperStream(onFrame) { onStreamFrame = onFrame; },
  fetch(url) {
    if (url === 'peer.png') {
      return new Promise(resolve => peerRequests.push(resolve));
    }
    return new Promise(() => {});
  },
  createImageBitmap: async blob => ({ frame: blob.frame, close() {} }),
  setTimeout: (fn) => setTimeout(fn, 0),
};
vm.createContext(sandbox);
vm.runInContext(script, sandbox, { filename: 'compare.html' });

const peerCanvas = element('peer');
const peerStaleNote = element('peerStale');
const diffstat = element('diffstat');

// The stale decision on its own.
assert.equal(sandbox.peerFeedStale(200), false, '200 is a fresh frame');
assert.equal(sandbox.peerFeedStale(204), false, '204 means no frame yet');
assert.equal(sandbox.peerFeedStale(502), true, '502 is an unavailable feed');
assert.equal(sandbox.peerFeedStale(404), true, '404 is an unavailable feed');
assert.equal(sandbox.peerFeedStale(0), true, 'a failed request is unavailable');
assert.equal(sandbox.peerFeedStale(null), true, 'a failed request is unavailable');

const waitFor = async (what, predicate) => {
  for (let i = 0; i < 500; i++) {
    if (predicate()) return;
    await new Promise(r => setTimeout(r, 5));
  }
  throw new Error('timed out waiting for ' + what);
};

const respond = async (status, grey) => {
  await waitFor('a pending peer request', () => peerRequests.length > 0);
  const resolve = peerRequests.shift();
  resolve({
    status,
    blob: async () => ({ frame: grey }),
  });
  // Let the loop consume the answer and park on its next request before the
  // next step is checked.
  await waitFor('the next peer request', () => peerRequests.length > 0);
};

const stream = (grey) => onStreamFrame(grey, 0, 0, W, H);

(async () => {
  const A = frame(200);
  const B = frame(10);

  stream(A);
  await respond(200, A);
  await waitFor('the first comparison', () => diffstat.textContent.includes('0.00%'));
  assert.equal(peerStaleNote.hidden, true, 'a fresh frame is not marked stale');
  assert.equal(peerCanvas.classList.contains('stale'), false);

  // Same frame again: still 0.00%.
  stream(A);
  await respond(200, A);
  assert.ok(diffstat.textContent.includes('0.00%'), diffstat.textContent);

  // The prototype feed fails with 502: the last frame stays, marked stale, and
  // the comparison pauses.
  await respond(502, null);
  assert.equal(peerStaleNote.hidden, false, 'the stale hint appears on 502');
  assert.equal(peerCanvas.classList.contains('stale'), true, 'the last frame is dimmed');
  assert.equal(peerCanvas.frame, A, 'the last prototype frame stays on screen');
  assert.ok(diffstat.textContent.includes('0.00%'), 'the percentage pauses at 0.00%');
  const frozenText = diffstat.textContent;
  const frozenOverlay = element('over').overData;
  assert.ok(frozenOverlay, 'the overlay was drawn before the outage');

  // Only the FlipCTL frame changes. The overlay and percentage must not move
  // against the stale prototype frame.
  stream(B);
  assert.equal(diffstat.textContent, frozenText, 'the percentage stays paused');
  assert.ok(diffstat.textContent.includes('0.00%'), 'no 100.00% against a stale frame');
  assert.equal(element('over').overData, frozenOverlay, 'the overlay was not redrawn while stale');
  assert.equal(peerStaleNote.hidden, false, 'the stale hint stays up');

  // A fresh prototype frame arrives: the hint goes away and counting resumes.
  await respond(200, A);
  await waitFor('counting to resume', () => diffstat.textContent.includes('100.00%'));
  assert.equal(peerStaleNote.hidden, true, 'the stale hint clears on a fresh frame');
  assert.equal(peerCanvas.classList.contains('stale'), false);
  assert.equal(peerCanvas.frame, A, 'the new prototype frame is drawn');
  assert.notEqual(element('over').overData, frozenOverlay, 'the overlay resumed');

  // 204 is not an outage: the page keeps going without marking the frame stale.
  await respond(204, null);
  assert.equal(peerStaleNote.hidden, true, '204 does not mark the frame stale');
  assert.equal(peerCanvas.classList.contains('stale'), false);
  assert.ok(diffstat.textContent.includes('100.00%'), diffstat.textContent);

  console.log('compare flow: ok');
})().catch(err => {
  console.error(err);
  process.exit(1);
});
