// Fixed side projection in the 1774 × 887 car texture’s pixel coordinates.
// Build a net between each pair of edges, with extra ribs on curved panels.
function wireframe() {
  const vertices = [], indices = [];
  function grid(cols, rows, point, triangulate = false) {
    for (let j = 0; j <= rows; j++) {
      for (let i = 0; i <= cols; i++) {
        const [x,y] = point(i / cols, j / rows);
        const k = vertices.length / 3;
        const p = carPlacement.transformPoint({x, y});
        vertices.push(p.x / 1774, p.y / 887, 0);
        if (i) indices.push(k-1,k);
        if (j) indices.push(k-cols-1,k);
        if (triangulate && i && j) indices.push(k-cols-2,k);
      }
    }
  }

  function curve([a,b,c,d], t) {
    const s = 1-t;
    return a*s*s*s + 3*b*t*s*s + 3*c*t*t*s + d*t*t*t;
  }
  function panel(cols, rows, ax, ay, bx, by, triangles = false) {
    grid(cols, rows, (u,v) => [
      curve(ax,u)*(1-v) + curve(bx,u)*v,
      curve(ay,u)*(1-v) + curve(by,u)*v
    ], triangles);
  }

  // Rounded tread shoulders, concentric sidewall rings and radial wheel spokes.
  function wheel(cx,cy,rx,ry,width,rise,lean) {
    function ring(angle, radius, depth) {
      const y = Math.sin(angle)*ry*radius;
      return [cx + rx*radius*Math.cos(angle) - depth*width - y*lean, cy + y - depth*rise];
    }
    grid(68, 18, (u,v) => ring(u*2*Math.PI, 1-.08*(2*v-1)**10, v), true);
    for (const depth of [0,1]) {
      grid(68, 8, (u,v) => ring(u*2*Math.PI, .65+.27*v, depth));
    }
    grid(36, 7, (u,v) => ring(u*2*Math.PI + v*.23, .08+.57*v, 0), true);
  }
  wheel(399,511,103,127,68,31,.28);
  wheel(651,729,110,128,63,38,.22);
  wheel(1327,270,99,124,68,34,.21);
  wheel(1592,431,100,136,68,37,.19);

  // Front wing planes and end plates, split at the nose.
  panel(28,14,[40,55,80,132],[670,718,770,802],[207,215,253,278],[576,582,600,631],true);
  panel(42,14,[132,186,273,339],[802,820,859,866],[278,321,426,477],[674,706,716,734],true);
  panel(26,5,[338,381,344,480],[866,795,774,733],[355,448,395,488],[857,788,812,779]);
  panel(20,5,[66,112,72,211],[651,557,570,527],[78,143,105,207],[645,572,595,575]);
  panel(36,5,[129,222,296,344],[801,834,865,869],[225,317,416,502],[770,801,826,831]);

  // Suspension links between the hubs and the chassis.
  for (const [x,y,ex,ey] of [
    [354,476,493,563],[402,447,490,477],[336,510,418,555],
    [552,617,506,573],[532,644,416,619],[520,705,417,663],
    [1353,341,1506,364],[1350,343,1487,303],[1375,394,1498,360]
  ]) {
    grid(18,3,(u,v) => [x+(ex-x)*u, y+(ey-y)*u+11*v]);
  }

  // Nose, sidepod, engine cover and floor.
  panel(68,20,[132,197,404,584],[763,670,426,413],[159,341,521,704],[775,653,524,506],true);
  panel(26,7,[134,129,132,165],[757,768,777,776],[148,154,168,181],[742,760,761,767]);
  panel(52,12,[559,780,972,1160],[571,439,656,303],[679,916,886,1400],[532,632,469,385],true);
  panel(70,17,[678,943,1188,1370],[543,629,401,380],[786,914,1225,1386],[675,650,505,457],true);
  panel(25,6,[782,834,827,811],[676,649,571,568],[815,856,868,824],[668,636,564,560]);
  panel(38,10,[1082,1150,1177,1428],[175,103,181,257],[1113,1164,1210,1390],[244,314,234,273],true);
  panel(32,9,[1128,1176,1260,1387],[410,284,243,272],[1193,1284,1431,1386],[417,340,315,271]);
  panel(54,9,[743,871,1271,1493],[772,757,599,557],[732,854,1236,1474],[734,706,562,503],true);

  // Cockpit rim, halo, air intake and mirrors.
  panel(46,6,[594,770,1104,1152],[447,588,515,298],[602,769,1100,1128],[432,554,512,276]);
  panel(28,7,[575,630,707,764],[454,386,329,264],[621,678,761,792],[461,379,322,329]);
  panel(30,6,[742,781,869,961],[289,215,221,222],[782,831,898,965],[296,239,247,251]);
  panel(26,5,[740,759,840,934],[327,318,336,332],[753,785,895,928],[284,295,308,321]);
  panel(30,8,[1124,1120,1073,1077],[244,258,229,190],[1124,1136,1085,1077],[244,192,146,190]);
  for (const [x,y,w] of [[621,313,32],[705,467,40]]) {
    grid(30,5,(u,v) => [x+w*Math.cos(u*2*Math.PI),y+19*Math.sin(u*2*Math.PI)+v*14]);
    grid(10,4,(u,v) => [x-10+20*u,y+22+50*v]);
  }

  // Rear wing, stanchion and end plates.
  panel(38,12,[1535,1603,1681,1746],[9,43,82,117],[1407,1450,1554,1618],[81,114,169,196],true);
  panel(38,4,[1411,1455,1557,1618],[76,108,159,189],[1409,1451,1559,1611],[96,119,183,203]);
  panel(26,7,[1571,1626,1596,1748],[262,139,174,117],[1616,1682,1737,1748],[314,243,201,117],true);
  panel(24,7,[1366,1411,1381,1534],[141,26,47,10],[1413,1472,1497,1534],[222,108,80,10]);
  panel(19,5,[1427,1463,1536,1573],[236,200,69,85],[1483,1506,1555,1591],[245,193,93,91]);
  return {vertices, indices};
}
