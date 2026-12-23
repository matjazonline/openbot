const baseURL = portraitURL;
const revealURL = helmetURL;
const baseEffect = 'color.rgb *= 1. - .48 * reveal * smoothstep(.52,.76,uv.y);';

const vertexShader = `#version 300 es
layout(location=0) in vec3 point;
uniform highp int layer;
uniform vec2 size;
uniform vec2 pointer;
uniform vec2 layoutY;
uniform sampler2D baseImage;
out vec2 uv;
out float scanHeight;

void main() {
  uv = point.xy;
  scanHeight = point.y;
  vec2 pos = point.xy;
  if (layer > 0) {
    bool driver = layer == 1;
    float scale = driver ? .97 : .78;
    vec2 pivot = driver ? vec2(.5,.34) : vec2(.5);
    vec3 local = point - vec3(pivot, driver ? .11 : .23);
    vec2 look = pointer * .5;
    if (driver) {
      vec2 pixels = vec2(textureSize(baseImage, 0));
      local.x *= pixels.x / pixels.y;
      // Follow the beard's curved lower edge in the photo. Only the neck
      // blends between the head's rotation and the stationary collar.
      float side = clamp(point.x - .49, -.12, .12);
      float jaw = .713 - 10. * side * side;
      look *= 1. - smoothstep(jaw, jaw + .065, point.y);
    } else {
      // The shell spans rows 138–1928 in the square, transparent artwork.
      uv = (vec2(129., 138.) + point.xy * 1790.) / 2048.;
    }
    vec2 angle = look * (driver ? vec2(.024, .016) : vec2(.05));
    float x = local.x*cos(angle.x) + local.z*sin(angle.x);
    float z = local.z*cos(angle.x) - local.x*sin(angle.x);
    float y = local.y*cos(angle.y) + z*sin(angle.y);
    scanHeight -= point.z * .16;
    vec2 projected = (vec2(x,y)+pivot-vec2(.5,0.))*scale;
    projected.y += driver ? .015 : -.041;
    projected -= look * (driver ? vec2(.008, .005) : vec2(.012));
    pos = vec2(.5, layoutY.x) + projected * layoutY.y * vec2(size.y/size.x,1.);
  }
  gl_Position = vec4(pos * vec2(2.,-2.) + vec2(-1.,1.),0.,1.);
}`;

function layout(width, height, wipe) {
  const mobile = innerWidth <= 768;
  const top = mobile ? (innerHeight <= 660 ? .20 : Math.max(.25, 162 / innerHeight)) : .115;
  const scale = mobile ? Math.max(.79, (1 - top) / .985) : .976;
  // Fit the .864-wide shell on narrow screens. Anchor the whole portrait
  // at its lower edge so the jacket stays in frame throughout the wipe.
  const fit = .96 * width / (height * .78 * .864);
  const zoomOut = Math.max(0, scale - fit) * wipe;
  return [top + .985 * zoomOut, scale - zoomOut];
}

function prepareImages(driver, shell) {
  return [driver, shell];
}

function scene(gl, driver, shell) {
  return createRenderer(gl, driver, shell, surface(portraitDepth), surface(shellDepth));
}
