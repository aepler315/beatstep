// Tap test (12 sec 5): 16 clicks at 600 ms; the player taps along; the median offset
// (after outliers are dropped) becomes the audio offset.
import { tap_clicks, tap_offset } from '../pkg/mpe_wasm.js';
import { ctxUsAt, outputLatencyUs } from './audio.js';

/**
 * Plays the clicks and collects taps (Space, a key or a touch). Resolves to
 * `{ offset_us, used }` or `{ try_again: true, used }`.
 * @param {AudioContext} ctx
 */
export function runTapTest(ctx, onTap = () => {}) {
  return new Promise((resolve) => {
    const t0 = Math.round((ctx.currentTime + 1.0) * 1e6);
    const clicks = Array.from(tap_clicks(t0));
    for (const c of clicks) {
      const o = ctx.createOscillator();
      const g = ctx.createGain();
      o.frequency.value = 1000;
      g.gain.setValueAtTime(0.5, c / 1e6);
      g.gain.exponentialRampToValueAtTime(0.001, c / 1e6 + 0.05);
      o.connect(g).connect(ctx.destination);
      o.start(c / 1e6);
      o.stop(c / 1e6 + 0.06);
    }
    // Taps are what the player heard: compare them with when the clicks left the speakers.
    // ctxUsAt gives the scheduling clock the clicks were placed on; subtracting the reported
    // latency once gives when they reached the speakers (12 sec 1).
    const lat = outputLatencyUs(ctx);
    const taps = [];
    const tap = (e) => {
      if (e.type === 'keydown' && e.code === 'Escape') return;
      // A tap is only a tap: Space or Enter on a focused button (Tap test itself) would press it
      // again and start a second test (SPEC-NOTES 57k).
      if (e.type === 'keydown') e.preventDefault();
      if (e.type === 'keydown' && e.repeat) return;
      taps.push(Math.round(ctxUsAt(ctx, e.timeStamp, lat) - lat));
      onTap(taps.length);
    };
    window.addEventListener('keydown', tap);
    window.addEventListener('pointerdown', tap);
    const end = clicks[clicks.length - 1] / 1e6 + 1.0;
    const wait = () => {
      if (ctx.currentTime < end) return setTimeout(wait, 100);
      window.removeEventListener('keydown', tap);
      window.removeEventListener('pointerdown', tap);
      resolve(JSON.parse(tap_offset(JSON.stringify(taps), JSON.stringify(clicks))));
    };
    wait();
  });
}
