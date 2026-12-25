// Stations measured on the Busy Bots shell, in units of its visible height.
// Each gives height from the crown, half-width and depth radius.
const profile = [
  [.50,.432,.50], [.537,.429,.50], [.593,.422,.494], [.649,.414,.484],
  [.705,.402,.48], [.761,.386,.468], [.817,.366,.452], [.873,.352,.426],
  [.901,.340,.393], [.928,.308,.32], [.956,.266,.26], [.973,.215,.21],
  [.984,.151,.15], [.996,.071,.07], [1,0,0]
];

function shellRadius(y) {
  // Broaden the upper dome while keeping a horizontal tangent at the crown.
  if (y <= .5) {
    const depth = Math.sqrt(y * (1 - y));
    return [(.864 + .48 * (.5 - y) ** 2) * depth, depth];
  }
  let i = 1;
  while (i < profile.length - 1 && y > profile[i][0]) i++;
  const a = profile[i - 1], b = profile[i];
  const t = (y - a[0]) / (b[0] - a[0]);
  return [a[1] + t * (b[1] - a[1]), a[2] + t * (b[2] - a[2])];
}

function shellDepth(x, y) {
  const [radius, depth] = shellRadius(y);
  const fraction = Math.min(1, Math.abs(x - .5) / Math.max(.001, radius));
  return depth * Math.sqrt(1 - fraction * fraction);
}

function portraitDepth(x, y) {
  // Shallow, continuous relief keeps adjacent features together during a turn.
  const side = (x - .493) / .17;
  const height = (y - .36) / .37;
  const face = .18 - .06 * side * side - .03 * height * height;
  const nose = .025 * Math.exp(-((x - .49) ** 2 / .0016 + (y - .44) ** 2 / .0081));
  return Math.max(0, face + nose);
}

function surface(depth) {
  const vertices = [], indices = [], n = 112;
  for (let j = 0; j <= n; j++) {
    for (let i = 0; i <= n; i++) {
      const x = i / n, y = j / n;
      vertices.push(x, y, depth(x, y));
      if (i && j) {
        const k = j * (n + 1) + i;
        indices.push(k-n-2, k-n-1, k, k, k-1, k-n-2);
      }
    }
  }
  return {vertices, indices};
}

function wireframe() {
  const vertices = [], indices = [];
  const vertex = (x, y, z) => {
    vertices.push(x, y, z);
    return vertices.length / 3 - 1;
  };

  // Closed triangulated rings expose the rear edges of the shell as well.
  // Leave the visor less dense than the shell, with extra rows at the seals.
  const crownAngle = Math.acos(1 - 2 * .35);
  const rows = [...Array.from({length: 25}, (_,i) => .5 * (1 - Math.cos(crownAngle * i / 24))),
    .355,.36,.365,.405,.45,.455,.46,.54,.617,.626,.632,.637,.642,.65,
    ...Array.from({length: 24}, (_,i) => .66 + .34 * (1-(1-i/23)**1.45))];
  const count = 112;
  for (const [j, y] of rows.entries()) {
    const bend = Math.sin(Math.PI * y) * (.5-y) * .39;
    for (let i = 0; i < count; i++) {
      const a = 2 * Math.PI * i / count;
      const front = Math.cos(a);
      const side = Math.sin(a);
      const height = y + bend * side * side;
      const [radius, depth] = shellRadius(height);
      const k = vertex(.5 + radius * side, height, depth * front);
      const prev = i ? k-1 : k+count-1;
      indices.push(prev, k);
      if (j) {
        indices.push(k, k-count);
        if (y < .46 || y > .617) indices.push(k, prev-count);
      }
    }
  }

  // Each vent and fastener has a raised and a recessed edge.
  function rim(cx, cy, rx, ry, tilt, power = 1, copies = 1) {
    for (const side of copies === 2 ? [-1,1] : [1]) {
      const start = vertices.length / 3, n = 36;
      for (let ring = 0; ring < 6; ring++) {
        const scale = 1 - ring * .06;
        for (let i = 0; i < n; i++) {
          const a = 2 * Math.PI * i / n;
          const curve = t => Math.sign(t) * Math.abs(t)**power;
          const dx = rx * scale * curve(Math.cos(a));
          const dy = ry * scale * curve(Math.sin(a));
          const x = .5 + side * (cx - .5 + dx * (1 - dy * 6));
          const y = cy + dy + dx * tilt;
          const k = vertex(x, y, shellDepth(x,y) + .008 * Math.sin(ring));
          const next = start + ring * n + (i+1) % n;
          indices.push(k, next);
          if (ring) indices.push(k, k-n, k, next-n);
        }
      }
    }
  }
  rim(.586,.049,.032,.031,.32,.72,2);
  rim(.758,.11,.025,.035,.71,.72,2);
  rim(.5,.059,.012,.007,0);
  rim(.58,.112,.012,.009,.2,1,2);
  rim(.646,.69,.068,.025,-.23,.54,2);
  rim(.908,.402,.009,.023,-.1,1,2);
  rim(.91,.476,.012,.024,0,1,2);
  rim(.902,.515,.019,.021,0,.8,2);
  rim(.861,.624,.011,.024,.2,1,2);
  return {vertices, indices};
}
