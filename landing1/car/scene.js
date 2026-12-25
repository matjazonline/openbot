const baseURL = officeURL;
const revealURL = carURL;
// The cockpit and its wireframe share this placement in the office frame.
const carPlacement = new DOMMatrix().translate(1007, 210).rotate(4.5).translate(-999, -212);

// Both frames share the same coordinates, including the office portrait.
// Blend them once so a passing reveal edge cannot make the face translucent.
const baseEffect = 'color = mix(color, texture(revealImage, uv), reveal);';

function prepareImages(office, car) {
  function frame() {
    const canvas = document.createElement('canvas');
    canvas.width = car.naturalWidth;
    canvas.height = car.naturalHeight;
    return canvas.getContext('2d');
  }

  const desk = frame();
  desk.translate(999, 212);
  desk.scale(.65, .65);
  desk.drawImage(office, -991, -143);

  const cockpit = frame();
  cockpit.save();
  cockpit.setTransform(carPlacement);
  cockpit.drawImage(car, 0, 0);
  cockpit.restore();

  // Remove the alternate hair and face down to the headrest and halo.
  cockpit.save();
  cockpit.clip(new Path2D('M950 110 H1092 V180 L1078 203 L1070 219 L1030 230 L981 245 L973 218 L950 214 Z'));
  cockpit.clearRect(0, 0, car.naturalWidth, car.naturalHeight);
  cockpit.restore();

  // Continue the dark headrest behind the smaller ear in the office shot.
  const padding = cockpit.createLinearGradient(1066, 215, 1050, 249);
  padding.addColorStop(0, '#434347');
  padding.addColorStop(1, '#101012');
  cockpit.fillStyle = padding;
  cockpit.fill(new Path2D('M1034 209 L1076 220 Q1068 241 1047 248 L1040 243 Z'));

  // Follow the office speaker, ear and collar. Keep the beard, leaving the
  // bottom of the neck to meet the yellow suit collar in the cockpit.
  cockpit.clip(new Path2D('M960 120 H1076 V183 L1061 201 L1059 211 C1066 216 1052 238 1043 240 L1034 255 Q999 292 978 269 L971 246 Q967 232 971 213 L960 212 Z'));
  cockpit.globalCompositeOperation = 'copy';
  cockpit.drawImage(desk.canvas, 0, 0);
  return [desk.canvas, cockpit.canvas];
}

const vertexShader = `#version 300 es
layout(location=0) in vec3 point;
uniform highp int layer;
uniform vec2 size;
uniform vec2 layoutY;
out vec2 uv;
out float scanHeight;

void main() {
  uv = point.xy;
  vec2 pos = uv;
  scanHeight = point.y;
  if (layer > 0) {
    pos = vec2(.5,layoutY.x) + (pos-vec2(.5,0.)) * layoutY.y * vec2(2.*size.y/size.x,1.);
  }
  gl_Position = vec4(pos * vec2(2.,-2.) + vec2(-1.,1.),0.,1.);
}`;

function layout(width, height) {
  const mobile = innerWidth <= 768;
  const top = mobile ? (innerHeight <= 450 ? 48 : innerHeight <= 660 ? 84 : 166) : 0;
  const bottom = mobile ? 65 : 0;
  const available = innerHeight - top - bottom;
  const center = (top + available / 2) / innerHeight;
  const fit = .97 * width / (2 * height);
  let scale = Math.min(.95, fit, available / innerHeight);
  // Keep the front wing clear of the race badge on squarer displays.
  if (!mobile && innerHeight > 450 && (1 - scale) * innerHeight / 2 < 170) {
    scale = Math.min(scale, (innerWidth - 2 * Math.max(100, .09 * innerWidth)) / (2 * innerHeight));
  }
  return [center - scale / 2, scale];
}

function scene(gl, desk, cockpit) {
  return createRenderer(gl, desk, cockpit, quad);
}
