// Controls (13 sec 9): keyboard, gamepad and touch, including one-button mode. Every change of
// the button state is reported with the event's own timestamp (performance.now domain), so the
// press acts at the moment it happened (12 sec 1, 13 sec 3.1).

export const LEFT = 1;
export const RIGHT = 2;
export const JUMP = 4;

const KEYS = {
  ArrowLeft: LEFT,
  KeyA: LEFT,
  ArrowRight: RIGHT,
  KeyD: RIGHT,
  Space: JUMP,
  KeyZ: JUMP,
  KeyW: JUMP,
  ArrowUp: JUMP,
};

const TEXT_INPUTS = new Set(['text', 'url', 'search', 'email', 'number', 'password', 'tel']);

/** A key pressed in a field the player types into stays with the field (the tileset link, the
 * visual offset). Buttons, checkboxes, sliders and menus keep the game keys. */
export function typingTarget(t) {
  if (!t) return false;
  if (t.isContentEditable) return true;
  if (t.tagName === 'TEXTAREA') return true;
  return t.tagName === 'INPUT' && TEXT_INPUTS.has(String(t.type || 'text').toLowerCase());
}

export class Controls {
  /** @param {(buttons: number, timeMs: number) => void} onChange */
  constructor(onChange, { oneButton = false } = {}) {
    this.onChange = onChange;
    this.oneButton = oneButton;
    /** Held key codes, each with its button: two keys on one button release it only together. */
    this.down = new Map();
    this.touch = 0;
    this.pad = 0;
    this.last = -1;
    this.handlers = [];
  }

  get keys() {
    let b = 0;
    for (const k of this.down.values()) b |= k;
    return b;
  }

  get buttons() {
    let b = this.keys | this.touch | this.pad;
    if (this.oneButton) b = (b & LEFT ? 0 : RIGHT) | (b & JUMP);
    return b;
  }

  /**
   * The state held before any event (right, in one-button mode), for the caller to apply at
   * the first tick. Later changes are reported against it.
   */
  held() {
    this.last = this.buttons;
    return this.last;
  }

  emit(t) {
    const b = this.buttons;
    if (b !== this.last) {
      this.last = b;
      this.onChange(b, t);
    }
  }

  on(target, type, fn, opts) {
    target.addEventListener(type, fn, opts);
    this.handlers.push(() => target.removeEventListener(type, fn, opts));
  }

  /** @param {HTMLElement} touchSurface */
  attach(touchSurface) {
    this.on(window, 'keydown', (e) => {
      const k = KEYS[e.code];
      if (!k || typingTarget(e.target)) return;
      e.preventDefault();
      // An autorepeat of a key already held changes nothing; one whose first press was missed
      // (held before attach or across a blur) counts as the press.
      if (this.down.has(e.code)) return;
      this.down.set(e.code, k);
      this.emit(e.timeStamp);
    });
    this.on(window, 'keyup', (e) => {
      const k = KEYS[e.code];
      if (!k) return;
      this.down.delete(e.code);
      this.emit(e.timeStamp);
    });
    this.on(window, 'blur', () => {
      this.down.clear();
      this.touch = 0;
      this.emit(performance.now());
    });
    const zones = (e) => {
      let b = 0;
      const r = touchSurface.getBoundingClientRect();
      for (const t of e.touches) {
        const x = (t.clientX - r.left) / r.width;
        if (this.oneButton) b |= x < 0.15 ? LEFT : JUMP; // brake zone at the left edge
        else b |= x < 0.25 ? LEFT : x < 0.5 ? RIGHT : JUMP;
      }
      this.touch = b;
      this.emit(e.timeStamp);
      e.preventDefault();
    };
    for (const type of ['touchstart', 'touchmove', 'touchend', 'touchcancel']) this.on(touchSurface, type, zones, { passive: false });
  }

  /** Gamepads have no events: poll once per frame. */
  pollGamepads() {
    const pads = navigator.getGamepads ? navigator.getGamepads() : [];
    let b = 0;
    for (const p of pads) {
      if (!p) continue;
      const ax = p.axes[0] || 0;
      if (p.buttons[14]?.pressed || ax < -0.5) b |= LEFT;
      if (p.buttons[15]?.pressed || ax > 0.5) b |= RIGHT;
      if (p.buttons[0]?.pressed) b |= JUMP;
    }
    if (b !== this.pad) {
      this.pad = b;
      this.emit(performance.now());
    }
  }

  detach() {
    for (const h of this.handlers) h();
    this.handlers = [];
  }
}
