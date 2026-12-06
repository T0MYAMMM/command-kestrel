// Isometric "machine miniature": the system volume is the slab; every consumer is a
// block whose footprint AREA is proportional to its bytes (an isometric treemap).
// Free space is the empty, dotted part of the slab. Pins carry status (static,
// no pulse). Wide screens label pins with callouts; below 620 px the pins are
// numbered and a legend list under the drawing replaces the callouts.

import { bytes, esc } from "./fmt.js";
import { statusIcon } from "./icons.js";
import { levelClass, levelLabel, t } from "./i18n.js";

const C30 = Math.cos(Math.PI / 6);
const S30 = 0.5;

const P = (x, y, z) => [(x - y) * C30, (x + y) * S30 - z];
const pts = (arr) => arr.map((p) => P(...p).map((v) => v.toFixed(2)).join(",")).join(" ");

const KIND = {
  windows: { top: "var(--iso-host-t)", left: "var(--iso-host-l)", right: "var(--iso-host-r)", h: 2.0 },
  wsl: { top: "var(--iso-wsl-t)", left: "var(--iso-wsl-l)", right: "var(--iso-wsl-r)", h: 3.3 },
  docker: { top: "var(--iso-dock-t)", left: "var(--iso-dock-l)", right: "var(--iso-dock-r)", h: 2.6 },
  system: { top: "var(--iso-sys-t)", left: "var(--iso-sys-l)", right: "var(--iso-sys-r)", h: 1.2 },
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
    s += `<polyline points="${pts([[x + w, y + 0.06, z], [x + w, y + d - 0.06, z]])}" fill="none" stroke="var(--iso-edge)" stroke-width="1" vector-effect="non-scaling-stroke"/>`;
  }
  return s;
}

/** Width below which callouts give way to a numbered legend. */
export const LEGEND_BELOW = 620;

/**
 * Render the scene into `scene`; `legend` (an <ol>) gets the numbered list
 * used on narrow screens. `onPick(key)` runs when a block, pin label or
 * legend row is chosen.
 */
export function renderHero(scene, data, onPick, legend) {
  const { total, consumers, levels } = data;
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

  const slab = { top: "var(--iso-slab-t)", left: "var(--iso-slab-l)", right: "var(--iso-slab-r)" };
  let svg = box(0, 0, -T, S, S, T, slab);
  // dotted free area
  if (freeFrac > 0.002) {
    const fy = usedDepth;
    svg += `<polygon points="${pts([[0.08, fy + 0.08, 0.002], [S - 0.08, fy + 0.08, 0.002], [S - 0.08, S - 0.08, 0.002], [0.08, S - 0.08, 0.002]])}" fill="url(#freeDots)" stroke="var(--iso-free-line)" stroke-width="1.2" stroke-dasharray="4 3" vector-effect="non-scaling-stroke"/>`;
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
      // Solid part = real usage; translucent part above = space that can be freed (still on the host).
      const hs = Math.max(0.15, h * (it.usedBytes / it.bytes));
      shape = box(x, y, 0, w, d, hs, k) +
        box(x, y, hs, w, d, h - hs, { top: "var(--iso-cap-t)", left: "var(--iso-cap-l)", right: "var(--iso-cap-r)" }) +
        `<polygon points="${pts([[x, y, h], [x + w, y, h], [x + w, y + d, h], [x, y + d, h]])}" fill="none" stroke="var(--info)" stroke-width="1.2" stroke-dasharray="3 2.5" vector-effect="non-scaling-stroke"/>`;
    } else {
      shape = box(x, y, 0, w, d, h, k);
    }
    const i = Math.min(0.18, w / 6, d / 6);
    const roof = `<polygon points="${pts([[x + i, y + i, h], [x + w - i, y + i, h], [x + w - i, y + d - i, h], [x + i, y + d - i, h]])}" fill="none" stroke="var(--iso-roof)" stroke-width="1" vector-effect="non-scaling-stroke"/>`;
    svg += `<g class="blk" data-key="${esc(it.key)}" style="cursor:pointer">${shape}${roof}${racks(x, y, w, d, h)}<title>${esc(it.label)}: ${esc(bytes(it.bytes))}</title></g>`;
    anchors.push({ ...it, at: P(x + w / 2, y + d / 2, h) });
  }
  // Disk pin at the front edge of the slab.
  anchors.push({ key: "disk", label: data.diskLabel, title: data.diskLabel, sub: data.diskSub, at: P(S, S * 0.72, 0), disk: true });

  // Fit projected bounds into the container.
  const corners = [[0, 0, -T], [S, 0, -T], [S, S, -T], [0, S, -T], [0, 0, 3.6], [S, 0, 3.6], [0, S, 3.6]].map((p) => P(...p));
  const minX = Math.min(...corners.map((c) => c[0])), maxX = Math.max(...corners.map((c) => c[0]));
  const minY = Math.min(...corners.map((c) => c[1])), maxY = Math.max(...corners.map((c) => c[1]));
  const narrowLegend = W < LEGEND_BELOW;
  const scale = Math.min((W * (narrowLegend ? 0.94 : 0.86)) / (maxX - minX), (H * (narrowLegend ? 0.9 : 0.82)) / (maxY - minY));
  const ox = W / 2 - ((minX + maxX) / 2) * scale;
  const oy = H * (narrowLegend ? 0.5 : 0.54) - ((minY + maxY) / 2) * scale;
  const toScreen = ([px, py]) => [ox + px * scale, oy + py * scale];

  let pins = "";
  let lines = "";
  const html = [];
  const rows = [];
  const shown = anchors.filter((a) => a.disk || a.bytes / total > 0.025);
  shown.forEach((a, i) => {
    const [sx, sy] = toScreen(a.at);
    const lvl = levelClass(levels[a.key] || "healthy");
    const color = { critical: "var(--crit)", watch: "var(--warn)", info: "var(--info)", healthy: "var(--ok)" }[lvl];
    const n = i + 1;
    if (narrowLegend) {
      pins += `<circle cx="${sx}" cy="${sy}" r="10" fill="${color}" stroke="var(--pin-ring)" stroke-width="2"/><text x="${sx}" y="${sy + 4}" text-anchor="middle" font-size="11" font-weight="700" fill="var(--on-status)">${n}</text>`;
    } else {
      const side = a.disk ? 1 : i % 2 === 0 ? -1 : 1;
      const cx = Math.min(W - 130, Math.max(130, sx + side * (40 + (i % 3) * 18)));
      const cy = Math.max(46, sy - 54 - (i % 2) * 26);
      lines += `<polyline points="${sx},${sy} ${sx},${cy + 2} ${cx},${cy + 2}" fill="none" stroke="var(--iso-leader)" stroke-width="1"/>`;
      pins += `<circle cx="${sx}" cy="${sy}" r="9" fill="${color}" stroke="var(--pin-ring)" stroke-width="2.5"/><circle cx="${sx}" cy="${sy}" r="3" fill="var(--pin-ring)"/>`;
      html.push(`<button class="callout ${lvl}" data-key="${esc(a.key)}" style="left:${cx}px;top:${cy}px" type="button" aria-label="${esc(`${a.title || a.label}: ${a.sub || ""}. ${levelLabel(lvl)}`)}">
      <span class="ic" aria-hidden="true">${statusIcon(lvl)}</span>
      <span aria-hidden="true"><span class="t1">${esc(a.title || a.label)}</span><br><span class="t2">${esc(a.sub || "")}</span></span></button>`);
    }
    rows.push(`<li><button type="button" data-key="${esc(a.key)}"><span class="n ${lvl}" aria-hidden="true">${n}</span><span><b>${esc(a.title || a.label)}</b><span class="sr-only">, ${esc(levelLabel(lvl))}</span></span><span class="t2">${esc(a.sub || "")}</span></button></li>`);
  });

  scene.classList.toggle("narrow", W < 620);
  scene.classList.toggle("legend-mode", narrowLegend);
  scene.innerHTML = `<svg viewBox="0 0 ${W} ${H}" role="img" aria-label="${esc(t("hero.aria", { name: data.diskName || "" }))}">
      <defs><pattern id="freeDots" width="0.22" height="0.22" patternUnits="userSpaceOnUse"><circle cx="0.06" cy="0.06" r="0.035" fill="var(--iso-free-dot)"/></pattern></defs>
      <g transform="translate(${ox} ${oy}) scale(${scale})" class="world">${svg}</g>
      ${lines}${pins}
    </svg>${html.join("")}`;
  if (legend) {
    legend.innerHTML = narrowLegend ? rows.join("") : "";
    legend.classList.toggle("on", narrowLegend);
    legend.querySelectorAll("[data-key]").forEach((el) => el.addEventListener("click", () => onPick(el.dataset.key)));
  }
  scene.querySelectorAll("[data-key]").forEach((el) => el.addEventListener("click", () => onPick(el.dataset.key)));
}

export function calloutText(c, distros) {
  if (c.kind === "wsl" && c.key.startsWith("wsl:")) {
    const d = distros.find((x) => `wsl:${x.name}` === c.key);
    const used = d?.used_bytes;
    return { title: c.label, sub: used != null ? t("hero.onHostReal", { v: bytes(c.bytes), real: bytes(used) }) : t("hero.onHost", { v: bytes(c.bytes) }) };
  }
  return { title: c.label, sub: bytes(c.bytes) };
}

