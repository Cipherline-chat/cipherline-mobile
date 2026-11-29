// Shared SVG path normaliser: any path data (relative, shorthand, arcs) and basic shapes to
// ABSOLUTE M/L/C/Q/Z, so each platform needs only a tiny parser. Used by extract-icons.mjs and
// extract-nav-glyphs.mts.
const K = 0.5522847498307936; // quarter-ellipse cubic handle
export const f = (n) => +n.toFixed(3);
export function ellipse(cx, cy, rx, ry) {
  return [
    ['M', cx + rx, cy],
    ['C', cx + rx, cy + ry * K, cx + rx * K, cy + ry, cx, cy + ry],
    ['C', cx - rx * K, cy + ry, cx - rx, cy + ry * K, cx - rx, cy],
    ['C', cx - rx, cy - ry * K, cx - rx * K, cy - ry, cx, cy - ry],
    ['C', cx + rx * K, cy - ry, cx + rx, cy - ry * K, cx + rx, cy],
    ['Z'],
  ];
}
export function rrect(x, y, w, h, rx, ry) {
  rx = Math.min(rx, w / 2);
  ry = Math.min(ry, h / 2);
  if (!rx || !ry) return [['M', x, y], ['L', x + w, y], ['L', x + w, y + h], ['L', x, y + h], ['Z']];
  const kx = rx * K, ky = ry * K;
  return [
    ['M', x + rx, y], ['L', x + w - rx, y], ['C', x + w - rx + kx, y, x + w, y + ry - ky, x + w, y + ry],
    ['L', x + w, y + h - ry], ['C', x + w, y + h - ry + ky, x + w - rx + kx, y + h, x + w - rx, y + h],
    ['L', x + rx, y + h], ['C', x + rx - kx, y + h, x, y + h - ry + ky, x, y + h - ry],
    ['L', x, y + ry], ['C', x, y + ry - ky, x + rx - kx, y, x + rx, y], ['Z'],
  ];
}
// SVG arc → cubic Béziers (W3C SVG 1.1 F.6.5 endpoint→centre conversion, ≤90° segments).
export function arcToCubics(x1, y1, rx, ry, phiDeg, fa, fs, x2, y2) {
  if (x1 === x2 && y1 === y2) return [];
  rx = Math.abs(rx); ry = Math.abs(ry);
  if (!rx || !ry) return [['L', x2, y2]];
  const phi = (phiDeg * Math.PI) / 180, cos = Math.cos(phi), sin = Math.sin(phi);
  const dx = (x1 - x2) / 2, dy = (y1 - y2) / 2;
  const x1p = cos * dx + sin * dy, y1p = -sin * dx + cos * dy;
  const lam = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
  if (lam > 1) { rx *= Math.sqrt(lam); ry *= Math.sqrt(lam); }
  const num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
  const den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
  let co = Math.sqrt(Math.max(0, num / den));
  if (fa === fs) co = -co;
  const cxp = (co * rx * y1p) / ry, cyp = (-co * ry * x1p) / rx;
  const cx = cos * cxp - sin * cyp + (x1 + x2) / 2, cy = sin * cxp + cos * cyp + (y1 + y2) / 2;
  const ang = (ux, uy, vx, vy) => {
    const a = Math.atan2(ux * vy - uy * vx, ux * vx + uy * vy);
    return a;
  };
  const t1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry);
  let dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry);
  if (!fs && dt > 0) dt -= 2 * Math.PI;
  if (fs && dt < 0) dt += 2 * Math.PI;
  const segs = Math.ceil(Math.abs(dt) / (Math.PI / 2) - 1e-9);
  const out = [];
  const d = dt / segs, k = (4 / 3) * Math.tan(d / 4);
  let a = t1;
  const pt = (t) => [cx + rx * Math.cos(t) * cos - ry * Math.sin(t) * sin, cy + rx * Math.cos(t) * sin + ry * Math.sin(t) * cos];
  const dpt = (t) => [-rx * Math.sin(t) * cos - ry * Math.cos(t) * sin, -rx * Math.sin(t) * sin + ry * Math.cos(t) * cos];
  for (let i = 0; i < segs; i++) {
    const b = a + d;
    const [px, py] = pt(a), [qx, qy] = pt(b), [dax, day] = dpt(a), [dbx, dby] = dpt(b);
    out.push(['C', px + k * dax, py + k * day, qx - k * dbx, qy - k * dby, i === segs - 1 ? x2 : qx, i === segs - 1 ? y2 : qy]);
    a = b;
  }
  return out;
}
export const ARGC = { M: 2, L: 2, H: 1, V: 1, C: 6, S: 4, Q: 4, T: 2, A: 7, Z: 0 };
export function tokenize(d) {
  const out = [];
  let i = 0, cmd = null, argIndex = 0;
  const numRe = /^[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?/;
  while (i < d.length) {
    const c = d[i];
    if (/[\s,]/.test(c)) { i++; continue; }
    if (/[a-zA-Z]/.test(c)) { cmd = c; out.push(c); argIndex = 0; i++; continue; }
    // Arc flags (args 3 and 4 of A) are single digits that may run together: "a1 1 0 011 1".
    if (cmd && cmd.toUpperCase() === 'A' && (argIndex % 7 === 3 || argIndex % 7 === 4) && (c === '0' || c === '1')) {
      out.push(Number(c)); i++; argIndex++; continue;
    }
    const m = numRe.exec(d.slice(i));
    if (!m) throw new Error(`bad path near "${d.slice(i, i + 12)}"`);
    out.push(Number(m[0])); i += m[0].length; argIndex++;
  }
  return out;
}
export function normalize(d) {
  const t = tokenize(d);
  const out = [];
  let i = 0, cmd = null, x = 0, y = 0, sx = 0, sy = 0, lastC = null, lastQ = null;
  while (i < t.length) {
    if (typeof t[i] === 'string') cmd = t[i++];
    else if (cmd === 'M') cmd = 'L';
    else if (cmd === 'm') cmd = 'l';
    const up = cmd.toUpperCase(), rel = cmd !== up, n = ARGC[up];
    const a = t.slice(i, i + n); i += n;
    const ox = rel ? x : 0, oy = rel ? y : 0;
    let nextC = null, nextQ = null;
    switch (up) {
      case 'M': x = a[0] + ox; y = a[1] + oy; sx = x; sy = y; out.push(['M', x, y]); break;
      case 'L': x = a[0] + ox; y = a[1] + oy; out.push(['L', x, y]); break;
      case 'H': x = a[0] + (rel ? x : 0); out.push(['L', x, y]); break;
      case 'V': y = a[0] + (rel ? y : 0); out.push(['L', x, y]); break;
      case 'C': { const c = [a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy, a[4] + ox, a[5] + oy]; out.push(['C', ...c]); nextC = [c[2], c[3]]; x = c[4]; y = c[5]; break; }
      case 'S': { const c1 = lastC ? [2 * x - lastC[0], 2 * y - lastC[1]] : [x, y]; const c = [a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy]; out.push(['C', ...c1, ...c]); nextC = [c[0], c[1]]; x = c[2]; y = c[3]; break; }
      case 'Q': { const c = [a[0] + ox, a[1] + oy, a[2] + ox, a[3] + oy]; out.push(['Q', ...c]); nextQ = [c[0], c[1]]; x = c[2]; y = c[3]; break; }
      case 'T': { const q = lastQ ? [2 * x - lastQ[0], 2 * y - lastQ[1]] : [x, y]; const e = [a[0] + ox, a[1] + oy]; out.push(['Q', ...q, ...e]); nextQ = q; x = e[0]; y = e[1]; break; }
      case 'A': { const ex = a[5] + ox, ey = a[6] + oy; out.push(...arcToCubics(x, y, a[0], a[1], a[2], a[3], a[4], ex, ey)); x = ex; y = ey; break; }
      case 'Z': out.push(['Z']); x = sx; y = sy; break;
      default: throw new Error(`unsupported command ${cmd}`);
    }
    lastC = nextC; lastQ = nextQ;
  }
  return out;
}

/** Segments as a compact absolute path string. */
export const segString = (segs) => segs.map(([c, ...v]) => c + v.map(f).join(' ')).join('');
