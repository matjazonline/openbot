// Velocities are measured in viewport widths. Advect them on a small square-cell
// grid, then let the fragment shader interpolate the field before thresholding.
class Wake {
  constructor(aspect) {
    this.width = 110;
    this.height = Math.max(12, Math.round(this.width / aspect));
    const grid = () => new Float32Array(this.width * this.height);
    this.x = grid();
    this.y = grid();
    this.u = grid();
    this.v = grid();
    this.divergence = grid();
    this.pressure = grid();
    this.nextPressure = grid();
    this.mask = new Uint8Array(this.x.length);
  }

  sample(field, x, y) {
    const w = this.width;
    x = Math.max(0, Math.min(w - 1.001, x));
    y = Math.max(0, Math.min(this.height - 1.001, y));
    const col = x | 0, row = y | 0, i = row * w + col;
    x -= col;
    y -= row;
    return (field[i] * (1 - x) + field[i + 1] * x) * (1 - y)
      + (field[i + w] * (1 - x) + field[i + w + 1] * x) * y;
  }

  step(px, py, dx, dy) {
    const {width: w, height: h, x, y, u, v, divergence, mask} = this;
    const dt = .014 * Math.max(w, h);
    const cx = Math.max(10, Math.min(w - 10, px * w));
    const cy = Math.max(10, Math.min(h - 10, py * h));

    for (let row = 1; row < h - 1; row++) {
      for (let col = 1; col < w - 1; col++) {
        const i = row * w + col;
        // Correct a backwards trace by half its round-trip error (BFECC).
        const a = col - dt * x[i], b = row - dt * y[i];
        const rx = col + .5 * dt * (x[i] - this.sample(x, a, b));
        const ry = row + .5 * dt * (y[i] - this.sample(y, a, b));
        const sx = rx - dt * this.sample(x, rx, ry);
        const sy = ry - dt * this.sample(y, rx, ry);
        const d2 = (col - cx) ** 2 + (row - cy) ** 2;
        const force = d2 < 324 ? 50 * (1 - Math.sqrt(d2) / 18) ** 2 : 0;
        u[i] = .96 * this.sample(x, sx, sy) + dx * force;
        v[i] = .96 * this.sample(y, sx, sy) + dy * force;
      }
    }

    // Project the velocity field. Central differences put the pressure
    // neighbours two cells away. The time step cancels in the gradient.
    for (let row = 1; row < h - 1; row++) {
      for (let i = row * w + 1; i < row * w + w - 1; i++) {
        divergence[i] = .5 * (u[i + 1] - u[i - 1] + v[i + w] - v[i - w]);
      }
    }
    let p = this.pressure, q = this.nextPressure;
    for (let pass = 0; pass < 4; pass++) {
      for (let row = 2; row < h - 2; row++) {
        for (let i = row * w + 2; i < row * w + w - 2; i++) {
          q[i] = .2 * (p[i + 2] + p[i - 2] + p[i + 2*w] + p[i - 2*w]) - divergence[i];
        }
      }
      [p, q] = [q, p];
    }
    for (let row = 1; row < h - 1; row++) {
      for (let i = row * w + 1; i < row * w + w - 1; i++) {
        x[i] = u[i] - .5 * (p[i + 1] - p[i - 1]);
        y[i] = v[i] - .5 * (p[i + w] - p[i - w]);
        // A signed horizontal component gives the leading and returning
        // sides of a curl different thicknesses.
        const speed = Math.sqrt(x[i] * x[i] + y[i] * y[i]);
        mask[i] = Math.min(255, Math.max(0, 510 * speed * (1 - x[i])));
      }
    }
  }
}
