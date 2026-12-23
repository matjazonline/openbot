const canvas = document.querySelector('canvas');
const base = document.querySelector('#fallback');
const overlay = new Image();
base.src = baseURL;
overlay.src = revealURL;

let fallbackBase = baseURL, fallbackReveal = revealURL;
const baseDescription = base.alt;
const menu = document.querySelector('#menu');
const effects = document.querySelector('#effects');
const touch = document.querySelector('#touch');
const badge = document.querySelector('.reveal');
const lock = document.querySelector('#lock');
const motion = document.querySelector('#motion');
const scan = document.querySelector('#scan');
const intro = document.querySelector('#intro');
const reduced = matchMedia('(prefers-reduced-motion: reduce)');
let moving = !reduced.matches, drawing = true, pinned = false, hovering = false;
let render, wake, frame, lastFrame, started, lastMove, tween;
let elapsed = 0, accumulator = 0, pace = 0, wipe = 0, x = 0, y = 0;
let mx = .5, my = .5, oldX = .5, oldY = .5, cursorX = .5, cursorY = .5;

function refresh() {
  if (!frame && started) frame = requestAnimationFrame(animate);
}

function updateReveal() {
  const end = Number(pinned || hovering);
  tween = {start: performance.now(), from: wipe, end, duration: end ? 1500 : 1000};
  if (!moving || !render) {
    wipe = end;
    tween = null;
  }
  if (!render) {
    base.src = end ? fallbackReveal : fallbackBase;
    base.alt = end ? base.dataset.revealAlt : baseDescription;
  }
  refresh();
}

function setLock(value) {
  pinned = value;
  for (const control of [touch, lock, badge]) control.setAttribute('aria-pressed', value);
  touch.querySelector('span').textContent = value ? 'Tap to unlock' : 'Tap to lock';
  badge.setAttribute('aria-label', (value ? 'Unlock ' : 'Lock ') + lock.textContent.toLowerCase());
  updateReveal();
}

function setMotion(value) {
  moving = value;
  motion.setAttribute('aria-pressed', value);
  document.body.classList.toggle('paused', !value);
  if (!value) {
    wake?.mask.fill(0);
    x = y = pace = 0;
    updateReveal();
  }
  refresh();
}
function toggleMenu(open) {
  menu.setAttribute('aria-expanded', open);
  effects.hidden = !open;
}
menu.onclick = () => toggleMenu(effects.hidden);
document.addEventListener('pointerdown', e => {
  if (!e.target.closest('header')) toggleMenu(false);
});
document.addEventListener('keydown', e => {
  if (e.key === 'Escape') {
    if (!effects.hidden) {
      toggleMenu(false);
      menu.focus();
    } else setLock(false);
  }
});
for (const control of [touch, lock, badge]) control.onclick = () => setLock(!pinned);
for (const event of ['pointerenter', 'pointerleave']) {
  badge.addEventListener(event, e => {
    if (e.pointerType === 'touch') return;
    hovering = event === 'pointerenter';
    if (!pinned) updateReveal();
  });
}
motion.onclick = () => setMotion(!moving);
scan.onclick = () => {
  drawing = !drawing;
  scan.setAttribute('aria-pressed', drawing);
  refresh();
};
reduced.onchange = () => setMotion(!reduced.matches);
document.addEventListener('pointermove', e => {
  if (!e.isPrimary || !moving) return;
  mx = e.clientX / innerWidth;
  my = e.clientY / innerHeight;
  lastMove = performance.now();
});

function resize() {
  const density = Math.min(2, devicePixelRatio, 2560 / innerWidth);
  canvas.width = Math.round(innerWidth * density);
  canvas.height = Math.round(innerHeight * density);
  wake = new Wake(innerWidth / innerHeight);
  refresh();
}

const ease = t => t < .5 ? 2 * t * t : 1 - 2 * (1-t)**2;
function updateFluid(now) {
  const idle = (now - lastMove - 2000) / 1000;
  let px = mx, py = my;
  if (idle > 0) {
    // Two loops down, a pause, two back up and a longer pause.
    const phase = idle % 9.5;
    const t = phase < 4 ? Math.min(1,phase / 2.5) : Math.max(0,1-(phase-4) / 2.5);
    px = .5 - .375 * Math.cos(4 * Math.PI * ease(t));
    py = .5 - .25 * Math.cos(Math.PI * t);
  }
  wake.step(px, py, px - cursorX, py - cursorY);
  cursorX = px;
  cursorY = py;
}

function animate(now) {
  frame = 0;
  const dt = Math.min(.08, Math.max(0,(now-lastFrame)/1000));
  lastFrame = now;
  if (!render) return;
  if (moving) {
    elapsed += dt;
    if (tween) {
      const t = Math.min(1, Math.max(0,(now-tween.start)/tween.duration));
      const progress = t === 0 || t === 1 ? t :
        t < .5 ? .5 * 2**(20*t-10) : 1 - .5 * 2**(10-20*t);
      wipe = tween.from + (tween.end - tween.from) * progress;
      if (t === 1) tween = null;
    }
    const lag = 1 - Math.exp(-dt*12);
    x += ((2*mx-1)*(1-wipe)-x)*lag;
    y += ((2*my-1)*(1-wipe)-y)*lag;
    pace = pace * Math.exp(-dt*7) + Math.hypot(mx-oldX,my-oldY) * .87;
    oldX = mx;
    oldY = my;
    accumulator += dt;
    while (accumulator >= 1/60) {
      accumulator -= 1/60;
      updateFluid(now-accumulator*1000);
    }
    refresh();
  }
  const reveal = moving ? Math.min(1, (now-started)/1700) : 1;
  render({wake, x, y, pace, time: moving ? elapsed : .4, wipe, scan: drawing, intro: 1-(1-reveal)**3});
}

async function start() {
  await Promise.all([base.decode(), overlay.decode()]);
  const images = prepareImages(base, overlay);
  const gl = canvas.getContext('webgl2', {alpha:false, antialias:true, depth:false});
  if (gl) {
    try {
      render = scene(gl, ...images);
    } catch (error) {
      console.error(error);
    }
  }
  if (render) {
    base.hidden = true;
    resize();
    window.addEventListener('resize', resize);
  } else {
    [fallbackBase, fallbackReveal] = images.map(image => image.src || image.toDataURL());
    base.src = fallbackBase;
    canvas.hidden = true;
    scan.hidden = true;
    motion.hidden = true;
  }
  started = lastFrame = performance.now();
  lastMove = started + 500;
  setMotion(moving);
  refresh();
  setTimeout(() => intro.classList.add('done'), 780);
  setTimeout(() => intro.remove(), 1500);
}
start().catch(error => {
  console.error(error);
  canvas.hidden = true;
  base.hidden = false;
  intro.remove();
});
