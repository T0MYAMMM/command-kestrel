// Isometric "machine miniature": the system volume is the slab; every consumer is a
// block whose footprint AREA is proportional to its bytes (an isometric treemap).
// Free space is the empty, dotted part of the slab. Pins carry status.

import { bytes, esc, pct } from "./fmt.js";
import { statusIcon } from "./icons.js";
import { levelClass, t } from "./i18n.js";

const C30 = Math.cos(Math.PI / 6);
const S30 = 0.5;

const P = (x, y, z) => [(x - y) * C30, (x + y) * S30 - z];
const pts = (arr) => arr.map((p) => P(...p).map((v) => v.toFixed(2)).join(",")).join(" ");

const KIND = {
  windows: { top: "#e6e8df", left: "#c9cdc0", right: "#b3b8aa", h: 2.0 },
  wsl: { top: "#ffffff", left: "#e4e5de", right: "#cfd1c8", h: 3.3 },
  docker: { top: "#dfe6e2", left: "#bcc8c2", right: "#a6b3ad", h: 2.6 },
  system: { top: "#d9d8cf", left: "#bdbcb1", right: "#a9a89d", h: 1.2 },
};
// The host OS block ("windows" in the API on every platform: Windows, Linux or macOS).
KIND.host = KIND.windows;

/** Split items (sorted desc) into a rectangle using balanced binary partition. */
function layout(items, x, y, w, d, out) {
  if (!items.length) return;
  if (items.length === 1) {
    out.push({ ...items[0], x, y, w, d });
    return;
  }
  const total = items.reduce((a, i) => a + i.value, 0);
  let acc = 0;
  let k = 0;
  while (k < items.length - 1 && acc + items[k].value <= total / 2) acc += items[k++].value;
  if (k === 0) acc = items[k++].value;
  const a = items.slice(0, k);
  const b = items.slice(k);
  const f = acc / total;
  if (w >= d) {
    layout(a, x, y, w * f, d, out);
    layout(b, x + w * f, y, w * (1 - f), d, out);
  } else {
    layout(a, x, y, w, d * f, out);
    layout(b, x, y + d * f, w, d * (1 - f), out);
  }
}

function box(x, y, z, w, d, h, c, extra = "") {
  const top = pts([[x, y, z + h], [x + w, y, z + h], [x + w, y + d, z + h], [x, y + d, z + h]]);
  const left = pts([[x, y + d, z], [x + w, y + d, z], [x + w, y + d, z + h], [x, y + d, z + h]]);
  const right = pts([[x + w, y, z], [x + w, y + d, z], [x + w, y + d, z + h], [x + w, y, z + h]]);
  return `<g ${extra}><polygon points="${left}" fill="${c.left}"/><polygon points="${right}" fill="${c.right}"/><polygon points="${top}" fill="${c.top}"/></g>`;
}

function racks(x, y, w, d, h) {
  // thin horizontal seams on the right face, like server racks / containers
  let s = "";
  const n = Math.max(1, Math.round(h / 0.45));
  for (let i = 1; i < n; i++) {
    const z = (h * i) / n;
    s += `<polyline points="${pts([[x + w, y + 0.06, z], [x + w, y + d - 0.06, z]])}" fill="none" stroke="rgba(35,38,31,.10)" stroke-width="1" vector-effect="non-scaling-stroke"/>`;
  }
  return s;
}

/** Render the scene; returns callout anchors. */
export function renderHero(scene, data, onPick) {
  const { total, consumers, levels, reduced } = data;
  const W = scene.clientWidth || 640;
  const H = scene.clientHeight || 430;
  const S = 10; // slab size in world units
  const T = 0.8; // slab thickness
  const items = consumers
    .filter((c) => c.bytes > 0)
    .map((c) => ({ ...c, value: (c.bytes / total) * S * S }))
    .sort((a, b) => b.value - a.value);
  const used = items.reduce((a, i) => a + i.value, 0);
  // Leave free space as a strip at the front-right of the slab.
  const freeFrac = Math.max(0, 1 - used / (S * S));
  const usedDepth = S * (1 - freeFrac);
  const placed = [];
  layout(items, 0, 0, S, Math.max(usedDepth, 0.01), placed);

  const slab = { top: "#a8b59b", left: "#8a977e", right: "#76836b" };
  let svg = box(0, 0, -T, S, S, T, slab);
  // dotted free area
  if (freeFrac > 0.002) {
    const fy = usedDepth;
    svg += `<polygon points="${pts([[0.08, fy + 0.08, 0.002], [S - 0.08, fy + 0.08, 0.002], [S - 0.08, S - 0.08, 0.002], [0.08, S - 0.08, 0.002]])}" fill="url(#freeDots)" stroke="#f3f5ef" stroke-width="1.2" stroke-dasharray="4 3" vector-effect="non-scaling-stroke"/>`;
  }
  const anchors = [];
  placed.sort((a, b) => a.x + a.w / 2 + a.y + a.d / 2 - (b.x + b.w / 2 + b.y + b.d / 2));
  for (const it of placed) {
    const k = KIND[it.kind] || KIND.windows;
    const g = 0.09;
    const x = it.x + g, y = it.y + g, w = Math.max(0.05, it.w - 2 * g), d = Math.max(0.05, it.d - 2 * g);
    const h = k.h;
    let shape;
    if (it.usedBytes !== undefined && it.usedBytes < it.bytes) {
      // Solid part = real usage; translucent part above = reclaimable (still on the host).
      const hs = Math.max(0.15, h * (it.usedBytes / it.bytes));
      shape = box(x, y, 0, w, d, hs, k) +
        box(x, y, hs, w, d, h - hs, { top: "rgba(255,255,255,.55)", left: "rgba(251,241,223,.75)", right: "rgba(240,223,191,.75)" }) +
        `<polygon points="${pts([[x, y, h], [x + w, y, h], [x + w, y + d, h], [x, y + d, h]])}" fill="none" stroke="#c98a1b" stroke-width="1.2" stroke-dasharray="3 2.5" vector-effect="non-scaling-stroke"/>`;
    } else {
      shape = box(x, y, 0, w, d, h, k);
    }
    const i = Math.min(0.18, w / 6, d / 6);
    const roof = `<polygon points="${pts([[x + i, y + i, h], [x + w - i, y + i, h], [x + w - i, y + d - i, h], [x + i, y + d - i, h]])}" fill="none" stroke="rgba(35,38,31,.12)" stroke-width="1" vector-effect="non-scaling-stroke"/>`;
    svg += `<g class="blk" data-key="${esc(it.key)}" style="cursor:pointer">${shape}${roof}${racks(x, y, w, d, h)}<title>${esc(it.label)}: ${esc(bytes(it.bytes))}</title></g>`;
    anchors.push({ ...it, at: P(x + w / 2, y + d / 2, h) });
  }
  // Disk pin at the front edge of the slab.
  anchors.push({ key: "disk", label: data.diskLabel, at: P(S, S * 0.72, 0), disk: true });

  // Fit projected bounds into the container.
  const corners = [[0, 0, -T], [S, 0, -T], [S, S, -T], [0, S, -T], [0, 0, 3.6], [S, 0, 3.6], [0, S, 3.6]].map((p) => P(...p));
  const minX = Math.min(...corners.map((c) => c[0])), maxX = Math.max(...corners.map((c) => c[0]));
  const minY = Math.min(...corners.map((c) => c[1])), maxY = Math.max(...corners.map((c) => c[1]));
  const scale = Math.min((W * 0.86) / (maxX - minX), (H * 0.82) / (maxY - minY));
  const ox = W / 2 - ((minX + maxX) / 2) * scale;
  const oy = H * 0.54 - ((minY + maxY) / 2) * scale;
  const toScreen = ([px, py]) => [ox + px * scale, oy + py * scale];

  let pins = "";
  let lines = "";
  const html = [];
  const sorted = anchors.filter((a) => a.disk || a.bytes / total > 0.025);
  sorted.forEach((a, i) => {
    const [sx, sy] = toScreen(a.at);
    const lvl = levelClass(levels[a.key] || "healthy");
    const side = a.disk ? 1 : i % 2 === 0 ? -1 : 1;
    const cx = Math.min(W - 130, Math.max(130, sx + side * (40 + (i % 3) * 18)));
    const cy = Math.max(46, sy - 54 - (i % 2) * 26);
    lines += `<polyline points="${sx},${sy} ${sx},${cy + 2} ${cx},${cy + 2}" fill="none" stroke="rgba(35,38,31,.45)" stroke-width="1"/>`;
    const color = { critical: "var(--crit)", watch: "var(--warn)", info: "var(--info)", healthy: "var(--ok)" }[lvl];
    pins += (lvl === "critical" && !reduced ? `<circle cx="${sx}" cy="${sy}" r="9" fill="${color}" class="pin-pulse"/>` : "") +
      `<circle cx="${sx}" cy="${sy}" r="9" fill="${color}" stroke="#fff" stroke-width="2.5"/><circle cx="${sx}" cy="${sy}" r="3" fill="#fff"/>`;
    html.push(`<button class="callout ${lvl}" data-key="${esc(a.key)}" style="left:${cx}px;top:${cy}px" type="button">
      <span class="ic">${statusIcon(lvl)}</span>
      <span><span class="t1">${esc(a.title || a.label)}</span><br><span class="t2">${esc(a.sub || "")}</span></span></button>`);
  });

  scene.classList.toggle("narrow", W < 680);
  scene.innerHTML = `<svg viewBox="0 0 ${W} ${H}" role="img" aria-label="${esc(t("hero.aria", { name: data.diskName || "" }))}">
      <defs><pattern id="freeDots" width="0.22" height="0.22" patternUnits="userSpaceOnUse"><circle cx="0.06" cy="0.06" r="0.035" fill="#eef1e9"/></pattern></defs>
      <g transform="translate(${ox} ${oy}) scale(${scale})" class="world">${svg}</g>
      ${lines}${pins}
    </svg>${html.join("")}`;
  scene.querySelectorAll("[data-key]").forEach((el) => el.addEventListener("click", () => onPick(el.dataset.key)));
}

/** Small decorative iso art for the category cards. */
export function miniArt(kind) {
  const W = 320, H = 150;
  let body = "";
  const slab = { top: "#b5c1aa", left: "#97a48b", right: "#84917a" };
  if (kind === "storage") {
    body += box(0, 0, -0.4, 6, 6, 0.4, slab);
    body += box(0.5, 0.5, 0, 2.4, 2.4, 1.9, KIND.wsl) + box(3.2, 0.5, 0, 2.3, 2.4, 1.2, KIND.docker) + box(0.5, 3.2, 0, 2.4, 2.3, 0.9, KIND.windows);
    body += box(3.2, 3.2, 0, 2.3, 2.3, 0.35, KIND.system);
  } else if (kind === "memory") {
    body += box(0, 0, -0.4, 6, 6, 0.4, slab);
    body += box(1, 1, 0, 4, 4, 0.5, { top: "#3a3e35", left: "#2a2d26", right: "#23261f" });
    for (let i = 0; i < 4; i++) body += box(1.3 + i * 0.95, 0.4, 0, 0.35, 0.6, 0.25, KIND.system) + box(5.0, 1.3 + i * 0.95, 0, 0.6, 0.35, 0.25, KIND.system);
    body += box(2, 2, 0.5, 2, 2, 0.12, { top: "#7d8a76", left: "#6a7664", right: "#5c6757" });
  } else {
    body += box(0, 0, -0.4, 6, 6, 0.4, slab);
    body += box(1, 1.5, 0, 3.6, 2.4, 1.3, KIND.wsl) + box(4.6, 2.3, 0, 0.45, 0.8, 0.8, KIND.docker);
    body += box(1.25, 1.75, 1.3, 2.2, 1.9, 0.06, { top: "#3e5c3a", left: "#2f4a2c", right: "#2a4127" });
  }
  const corners = [[0, 0, -0.4], [6, 0, -0.4], [6, 6, -0.4], [0, 6, -0.4], [0, 0, 2], [6, 6, 2]].map((p) => P(...p));
  const minX = Math.min(...corners.map((c) => c[0])), maxX = Math.max(...corners.map((c) => c[0]));
  const minY = Math.min(...corners.map((c) => c[1])), maxY = Math.max(...corners.map((c) => c[1]));
  const sc = Math.min((W * 0.62) / (maxX - minX), (H * 0.8) / (maxY - minY));
  const ox = W / 2 - ((minX + maxX) / 2) * sc, oy = H / 2 - ((minY + maxY) / 2) * sc;
  return `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid meet" aria-hidden="true"><g transform="translate(${ox} ${oy}) scale(${sc})">${body}</g></svg>`;
}

export function calloutText(c, distros) {
  if (c.kind === "wsl" && c.key.startsWith("wsl:")) {
    const d = distros.find((x) => `wsl:${x.name}` === c.key);
    const used = d?.used_bytes;
    return { title: c.label, sub: used != null ? t("hero.onHostReal", { v: bytes(c.bytes), real: bytes(used) }) : t("hero.onHost", { v: bytes(c.bytes) }) };
  }
  return { title: c.label, sub: bytes(c.bytes) };
}

export { pct };
