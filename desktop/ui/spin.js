// Shared by both renderers. Angles in radians, times in seconds.
const motion = Object.freeze({
  dragAngle: 1.55, // turn for one body width of pointer travel
  maxSpeed: 4.2, response: 14, friction: 1.55, tap: 1.8,
});
// Chat is a small, close-up object. Keep the desktop object's tuning independent.
const chatMotion = Object.freeze({
  dragAngle: 1.1, maxSpeed: 2.4, response: 10, friction: 1.72, tap: .95,
});

// `var` also exports this class when Cinnamon loads it as a GJS module.
var Spin = class Spin {
  constructor({ base = 0.5, chat = false } = {}) {
    this.motion = chat ? chatMotion : motion;
    this.base = base;
    this.yaw = Math.random() * 6;
    this.pitch = this.yaw * 0.6 + 0.5;
    this.vx = this.vy = this.extra = 0;
    this.idle = 1;
    this.held = false;
  }
  grab() {
    this.held = true;
    this.idle = this.vx = this.vy = this.dx = this.dy = 0;
  }
  drag(x, y, width) {
    const motion = this.motion;
    const scale = motion.dragAngle / Math.max(1, width);
    this.dx += x * scale;
    this.dy += y * scale;
    // Bound the lag so a fast swipe can't queue up several turns.
    const limit = Math.max(1, Math.hypot(this.dx, this.dy) * motion.response / motion.maxSpeed);
    this.dx /= limit;
    this.dy /= limit;
  }
  release(tapped, cancelled) {
    const motion = this.motion;
    this.held = false;
    if (cancelled) this.vx = this.vy = 0;
    else if (tapped) {
      this.vx = motion.tap;
      this.vy = -motion.tap * 0.3;
    } else {
      // Include the final movement even if pointerup came before the next frame.
      const carry = motion === chatMotion ? .37 : .5;
      this.vx += (this.dx * motion.response - this.vx) * carry;
      this.vy += (this.dy * motion.response - this.vy) * carry;
    }
  }
  step(dt, target = 0, energy = 1) {
    if (dt <= 0) return;
    const motion = this.motion;
    this.extra += (target - this.extra) * (1 - Math.exp(-4 * dt));
    if (this.held) {
      const follow = 1 - Math.exp(-motion.response * dt);
      // Accelerate into a drag instead of snapping to the pointer's speed.
      const response = motion === chatMotion ? 1 - Math.exp(-21 * dt) : 1;
      this.vx += (this.dx * follow / dt - this.vx) * response;
      this.vy += (this.dy * follow / dt - this.vy) * response;
      this.dx -= this.vx * dt;
      this.dy -= this.vy * dt;
    } else {
      const decay = Math.exp(-motion.friction * dt);
      this.vx *= decay;
      this.vy *= decay;
      this.idle += (1 - this.idle) * (1 - Math.exp(-1.2 * dt));
    }
    const tumble = (this.base + this.extra) * this.idle * energy;
    const x = this.vx + tumble, y = this.vy + tumble * 0.6;
    const scale = dt / Math.max(1, Math.hypot(x, y) / motion.maxSpeed);
    this.yaw += x * scale;
    this.pitch += y * scale;
  }
};

function grabbable(el, spin, onTouch, repaint) {
  const events = new AbortController();
  const on = (key, fn) => el.addEventListener(key, fn, { signal: events.signal });
  let last;
  on('pointerdown', e => {
    if (last || e.button !== 0) return;
    el.setPointerCapture(e.pointerId);
    last = { x: e.screenX, y: e.screenY, moved: 0, id: e.pointerId };
    spin.grab();
    onTouch();
    repaint?.();
    el.dispatchEvent(new CustomEvent('twyn-touch', { bubbles: true, detail: { x: e.clientX, y: e.clientY } }));
  });
  on('pointermove', e => {
    if (last?.id !== e.pointerId) return;
    const dx = e.screenX - last.x, dy = e.screenY - last.y;
    last.x = e.screenX; last.y = e.screenY;
    last.moved += Math.hypot(dx, dy);
    spin.drag(dx, dy, el.clientWidth * 0.6);
    if (repaint) { spin.step(1 / 30); repaint(); }
  });
  for (const name of ['pointerup', 'pointercancel', 'lostpointercapture']) on(name, e => {
    if (last?.id !== e.pointerId) return;
    spin.release(last.moved < 4, name !== 'pointerup');
    last = null;
  });
  return () => events.abort();
}
