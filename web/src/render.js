// Canvas renderer: draws the skin (11 sec 7) with the tileset's atlases, the player and the
// level's markers. Drawing never feeds back into the simulation.
import { cueLevel } from './frame.js';

const U = 65536;

/** Decodes the skin's run-length cells (`code*run,...`). */
export function unrle(s) {
  const out = [];
  for (const run of s.split(',')) {
    if (!run) continue;
    const [v, n] = run.split('*').map(Number);
    for (let i = 0; i < n; i++) out.push(v);
  }
  return out;
}

/**
 * Decodes a level's collision grid (03 sec 5: `(code, run)` LEB128 pairs in base64) into its
 * cells, row-major from the bottom row. Returns null for a grid that does not decode to
 * `width × height` cells of codes 0..3.
 */
export function gridCells(grid) {
  let bin;
  try {
    bin = atob(grid.rle);
  } catch {
    return null;
  }
  const total = grid.width * grid.height;
  const out = new Uint8Array(total);
  let pos = 0;
  const leb = () => {
    let v = 0;
    for (let shift = 0; shift <= 28; shift += 7) {
      if (pos >= bin.length) return -1;
      const b = bin.charCodeAt(pos++);
      v += (b & 0x7f) * 2 ** shift;
      if (!(b & 0x80)) return v;
    }
    return -1;
  };
  let n = 0;
  while (pos < bin.length) {
    const code = leb();
    const run = leb();
    if (code < 0 || code > 3 || run < 1 || n + run > total) return null;
    out.fill(code, n, n + run);
    n += run;
  }
  return n === total ? out : null;
}

/** Collision codes (03 sec 5) drawn as plain shapes when there is no tileset. */
const SOLID = 1;
const ONE_WAY = 2;
const HAZARD = 3;

async function bitmap(rgba, w, h) {
  if (!rgba.length || !w || !h) return null;
  const img = new ImageData(new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength), w, h);
  return createImageBitmap(img);
}

/**
 * Index of the animation frame shown for tile `t` at fractional beat `beat` and song time
 * `songS` (s), in [0, frames). Play starts a little before song time 0, so both can be
 * negative.
 */
export function animFrame(t, beat, songS) {
  const n = t.frames.length;
  let i = 0;
  if (t.anim === 'beat') i = Math.floor(beat);
  else if (t.anim === 'halfbeat') i = Math.floor(beat * 2);
  else if (t.anim === 'bar') i = Math.floor(beat / 4);
  else if (t.anim === 'fps') i = Math.floor(songS * (t.fps || 8));
  return ((i % n) + n) % n;
}

export class Renderer {
  /**
   * @param {HTMLCanvasElement} canvas
   * @param {any} tsView  a wasm TilesetView, or null for plain shapes
   */
  constructor(canvas, tsView) {
    this.canvas = canvas;
    this.g = canvas.getContext('2d');
    this.view = tsView;
    this.info = tsView ? JSON.parse(tsView.info()) : null;
    this.atlases = [];
    this.parallax = [];
    this.tilesVisible = 14;
  }

  async load() {
    if (!this.info) return;
    this.atlases = await Promise.all(this.info.atlases.map((d, i) => (d ? bitmap(this.view.atlas_rgba(i), d[0], d[1]) : null)));
    this.parallax = await Promise.all(
      this.info.parallax.map(async (p) => ({ ...p, img: p.size ? await bitmap(this.view.parallax_rgba(p.file), p.size[0], p.size[1]) : null })),
    );
  }

  setLevel(level, skin, physics) {
    this.level = level;
    this.skin = skin;
    this.physics = physics;
    // Without a skin (no tileset), terrain is drawn as plain shapes straight from the level's
    // collision grid, one shape per collision code.
    this.collision = skin ? unrle(skin.collision) : gridCells(level.grid);
    this.decor = skin ? unrle(skin.decor) : null;
    this.palette = skin ? skin.palette : [];
  }

  frameOf(key, beat, songS) {
    const t = this.info?.tiles[key];
    if (!t || !t.frames.length) return null;
    return { atlas: this.atlases[t.atlas], rect: t.frames[animFrame(t, beat, songS)] };
  }

  /**
   * @param {number[]} body  Game.visual_body() (or Game.body()): [x, y, vx, vy, grounded, dead, tick,
   *   locked, deaths, done], the state at the song time drawn; the camera follows it
   * @param {number} beat     fractional beat index heard now (beat pulse and animation)
   * @param {number} songUs   song time drawn
   * @param {{ fade?: number, cue?: boolean, cueDiv?: number }} opts  cueDiv: grid times per beat in
   *   the section heard (Game.grid_div), where the cue flashes
   */
  draw(body, beat, songUs, opts = {}) {
    const c = this.canvas;
    const g = this.g;
    const dpr = window.devicePixelRatio || 1;
    const w = Math.round(c.clientWidth * dpr);
    const h = Math.round(c.clientHeight * dpr);
    if (c.width !== w || c.height !== h) {
      c.width = w;
      c.height = h;
    }
    const px = h / this.tilesVisible;
    g.imageSmoothingEnabled = false;
    g.fillStyle = '#1d2333';
    g.fillRect(0, 0, w, h);
    if (!this.level) return;
    const sk = this.skin;
    const ox = sk ? 0 : 0;
    const originTy = sk ? sk.origin_ty : this.level.grid.origin_ty;
    const width = sk ? sk.width : this.level.grid.width;
    const height = sk ? sk.height : this.level.grid.height;
    // Camera: player a third from the left, vertically centred with some lead.
    const camX = body[0] / U - (w / px) / 3;
    const camTop = body[1] / U + this.tilesVisible * 0.6;
    const sx = (tx) => (tx - camX + ox) * px;
    const sy = (ty) => (camTop - ty) * px;

    for (const p of this.parallax) {
      if (!p.img) continue;
      const f = p.factor_permille / 1000;
      const scale = h / p.img.height;
      const iw = p.img.width * scale;
      const pulse = p.beat_pulse ? 1 + 0.02 * Math.max(0, 1 - (beat % 1) * 4) : 1;
      let x0 = -((camX * px * f) % iw);
      if (x0 > 0) x0 -= iw;
      for (let x = x0; x < w; x += iw) g.drawImage(p.img, x, h - h * pulse, iw, h * pulse);
    }

    const tilePx = this.info?.tile_px || 16;
    const c0 = Math.max(0, Math.floor(camX) - 1);
    const c1 = Math.min(width, Math.ceil(camX + w / px) + 1);
    for (const [cells, alpha] of [
      [this.decor, 1],
      [this.collision, 1],
    ]) {
      if (!cells) continue;
      g.globalAlpha = alpha;
      for (let row = 0; row < height; row++) {
        const ty = originTy + row;
        const y = sy(ty + 1);
        if (y > h || y + px < 0) continue;
        for (let col = c0; col < c1; col++) {
          const v = cells[row * width + col];
          if (!v) continue;
          if (!sk) {
            this.plainCell(v, sx(col), y, px);
            continue;
          }
          const key = this.palette[v];
          const fr = key && this.frameOf(key, beat, songUs / 1e6);
          if (fr && fr.atlas) {
            const [fx, fy, fw, fh] = fr.rect;
            g.drawImage(fr.atlas, fx, fy, fw || tilePx, fh || tilePx, Math.floor(sx(col)), Math.floor(y), Math.ceil(px), Math.ceil(px));
          } else {
            g.fillStyle = '#7a8bb5';
            g.fillRect(sx(col), y, px, px);
          }
        }
      }
    }
    g.globalAlpha = 1;

    // Checkpoints and goal.
    for (const cp of this.level.checkpoints || []) this.marker('checkpoint', cp.tx, cp.ty, sx, sy, px, beat, songUs, '#6fd08c');
    this.marker('goal', this.level.goal.tx, this.level.goal.ty, sx, sy, px, beat, songUs, '#f2c14e');

    // Player.
    const hw = (this.physics?.hitbox_w || 0.75 * U) / U;
    const hh = (this.physics?.hitbox_h || 0.9 * U) / U;
    const bx = sx(body[0] / U);
    const by = sy(body[1] / U + hh);
    const fr = sk?.sprites?.player && this.frameOf(sk.sprites.player, beat, songUs / 1e6);
    if (fr && fr.atlas) g.drawImage(fr.atlas, ...fr.rect, bx, by, hw * px, hh * px);
    else {
      g.fillStyle = body[7] ? '#a0a0a0' : '#ff6b6b';
      g.fillRect(bx, by, hw * px, hh * px);
    }

    if (opts.cue) {
      const k = cueLevel(beat, opts.cueDiv);
      g.fillStyle = `rgba(255,255,255,${0.25 * k})`;
      g.fillRect(0, 0, w, 6 * dpr);
    }
    if (opts.fade) {
      g.fillStyle = `rgba(0,0,0,${Math.min(1, opts.fade)})`;
      g.fillRect(0, 0, w, h);
    }
  }

  /** A collision cell without a tileset: solid block, one-way ledge or hazard spikes. */
  plainCell(code, x, y, px) {
    const g = this.g;
    if (code === SOLID) {
      g.fillStyle = '#7a8bb5';
      g.fillRect(x, y, px, px);
    } else if (code === ONE_WAY) {
      g.fillStyle = '#9fb0d8';
      g.fillRect(x, y, px, px * 0.25);
    } else if (code === HAZARD) {
      g.fillStyle = '#e05555';
      g.beginPath();
      g.moveTo(x, y + px);
      g.lineTo(x + px / 2, y + px * 0.3);
      g.lineTo(x + px, y + px);
      g.closePath();
      g.fill();
    }
  }

  marker(role, tx, ty, sx, sy, px, beat, songUs, color) {
    const key = this.skin?.sprites?.[role];
    const fr = key && this.frameOf(key, beat, songUs / 1e6);
    const x = sx(tx);
    const y = sy(ty + 1);
    if (fr && fr.atlas) this.g.drawImage(fr.atlas, ...fr.rect, x, y, px, px);
    else {
      this.g.fillStyle = color;
      this.g.fillRect(x + px * 0.4, y - px, px * 0.2, px * 2);
    }
  }
}
