const quad = {vertices:[0,0,0, 1,0,0, 1,1,0, 0,1,0], indices:[0,1,2,2,3,0]};

const fragmentShader = `#version 300 es
precision highp float;
uniform vec2 size;
uniform highp int layer;
uniform vec2 pointer;
uniform float time;
uniform float pace;
uniform float wipe;
uniform float density;
uniform float intro;
uniform sampler2D wake;
uniform sampler2D baseImage;
uniform sampler2D revealImage;
in vec2 uv;
in float scanHeight;
out vec4 color;

${simplex}

// The same moving field supplies both sides of each contour. Cursor speed
// displaces the nearby field along the diagonal and pushes back further out.
vec3 mapColor(vec2 st, float reveal) {
  float aspect = size.x / size.y;
  vec2 p = vec2(st.x*aspect, 1.-st.y);
  p.y = (p.y + 33.3333 * (1.-intro)) / (1. + 25. * (1.-intro));
  vec2 mouse = (.5 + pointer * vec2(.5,-.5)) * vec2(aspect,1.);
  float push = clamp((1.-3.*distance(mouse,p))*pace,-.75,1.);
  float warp = .25 + .25*snoise(vec3(p,time*.01));
  float field = 3. * snoise(vec3(p+warp+push*.15,time*.1));
  float distanceToLine = abs(fract(field+.5)-.5);
  float thickness = max(.00001, length(vec2(dFdx(field),dFdy(field))));
  float edge = 1.-smoothstep(.30,1.30,distanceToLine/(thickness*density));
  vec3 paper = vec3(251.,251.,249.)/255.;
  vec3 line = vec3(1.,1.,0.);
  vec3 fill = mix(vec3(233.,233.,228.),vec3(244.,244.,239.),step(1.,mod(field,2.)))/255.;
  return mix(mix(paper,line,edge*intro),fill,reveal);
}

// Cubic B-spline reconstruction with four bilinear texture reads. This keeps
// the silhouette continuous even when one cell spans many display pixels.
float sampleWake(vec2 st) {
  vec2 grid = vec2(textureSize(wake, 0));
  vec2 cell = st * grid - .5;
  vec2 t = fract(cell);
  vec2 a = (1.-t)*(1.-t)*(1.-t)/6.;
  vec2 b = (4.-6.*t*t+3.*t*t*t)/6.;
  vec2 d = t*t*t/6.;
  vec2 left = a+b;
  vec2 lo = (floor(cell)-.5+b/left)/grid;
  vec2 hi = (floor(cell)+1.5+d/(1.-left))/grid;
  return mix(mix(texture(wake,hi).r,texture(wake,vec2(lo.x,hi.y)).r,left.x),
             mix(texture(wake,vec2(hi.x,lo.y)).r,texture(wake,lo).r,left.x),left.y);
}

void main() {
  vec2 st = vec2(gl_FragCoord.x/size.x, 1.-gl_FragCoord.y/size.y);
  float flow = sampleWake(.025+.95*st);
  float width = max(.001, fwidth(flow)*.55);
  float trail = smoothstep(.4-width,.4+width,flow);
  float front = wipe + .2*sin(wipe*3.141593)*sin(st.x*3.141593);
  float reveal = max(trail, 1.-smoothstep(front,front+1./size.y,st.y));

  if (layer == 0) {
    color = vec4(mapColor(st,reveal),1.);
  } else if (layer == 1) {
    color = texture(baseImage, uv);
    ${baseEffect}
  } else if (layer == 2) {
    float scan = fract(scanHeight*.61 - time);
    color = vec4(0.,0.,0.,.085 * density * pow(scan,4.) * (1.-reveal));
  } else {
    color = texture(revealImage,uv);
    color.a *= reveal;
  }
}`;

function createRenderer(gl, base, overlay, baseMesh, revealMesh) {
  const program = gl.createProgram();
  for (const [type, source] of [[gl.VERTEX_SHADER, vertexShader], [gl.FRAGMENT_SHADER, fragmentShader]]) {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw Error(gl.getShaderInfoLog(shader));
    gl.attachShader(program, shader);
    gl.deleteShader(shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw Error(gl.getProgramInfoLog(program));
  gl.useProgram(program);
  gl.enable(gl.BLEND);
  gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);

  const uniform = {};
  for (const key of ['size','layer','pointer','time','density','pace','wipe','intro','layoutY','baseImage','revealImage','wake']) {
    uniform[key] = gl.getUniformLocation(program, key);
  }
  function texture(unit, location, image) {
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
    gl.uniform1i(location, unit);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    if (image) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image);
  }
  texture(1, uniform.baseImage, base);
  texture(2, uniform.revealImage, overlay);
  texture(0, uniform.wake);
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);

  function mesh({vertices, indices}, layer) {
    const vao = gl.createVertexArray();
    gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(vertices), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array(indices), gl.STATIC_DRAW);
    return () => {
      gl.uniform1i(uniform.layer, layer);
      gl.bindVertexArray(vao);
      gl.drawElements(layer === 2 ? gl.LINES : gl.TRIANGLES, indices.length, gl.UNSIGNED_SHORT, 0);
    };
  }
  const background = mesh(quad, 0);
  const baseImage = mesh(baseMesh, 1);
  const lines = mesh(wireframe(), 2);
  const revealImage = revealMesh && mesh(revealMesh, 3);

  return ({wake, x, y, pace, time, wipe, scan, intro}) => {
    const {width, height} = gl.canvas;
    gl.viewport(0, 0, width, height);
    gl.uniform2f(uniform.size, width, height);
    gl.uniform2f(uniform.layoutY, ...layout(width, height, wipe));
    gl.uniform2f(uniform.pointer, x, y);
    gl.uniform1f(uniform.time, time);
    gl.uniform1f(uniform.density, width / innerWidth);
    gl.uniform1f(uniform.pace, pace);
    gl.uniform1f(uniform.wipe, wipe);
    gl.uniform1f(uniform.intro, intro);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, wake.width, wake.height, 0, gl.RED, gl.UNSIGNED_BYTE, wake.mask);
    background();
    baseImage();
    if (scan && wipe < 1) lines();
    revealImage?.();
  };
}
