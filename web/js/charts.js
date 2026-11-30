// Small SVG chart kit: thin marks, 2px lines, 2px surface gaps, recessive axes,
// hover tooltips. Series use neutral sage inks; status colours stay for status.

import { esc } from "./fmt.js";
import { locale, t } from "./i18n.js";

const NS = "http://www.w3.org/2000/svg";
export const SERIES = ["var(--s1)", "var(--s2)", "var(--s3)", "var(--s4)"];

function tipFor(box) {
  let tip = box.querySelector(".chart-tip");
  if (!tip) {
    tip = document.createElement("div");
    tip.className = "chart-tip";
    box.appendChild(tip);
  }
  return tip;
}

/** Semicircle gauge with stacked segments [{value, color, label}] out of `max`. */
export function gauge(segments, max, { size = 220, stroke = 16 } = {}) {
  const r = (size - stroke) / 2;
  const cx = size / 2;
  const cy = size / 2;
  const len = Math.PI * r;
  const arc = `M ${cx - r} ${cy} A ${r} ${r} 0 0 1 ${cx + r} ${cy}`;
  let offset = 0;
  const gap = 2;
  const parts = segments
    .filter((s) => s.value > 0)
    .map((s) => {
      const l = Math.max(0, (s.value / max) * len - gap);
      const el = `<path d="${arc}" fill="none" stroke="${s.color}" stroke-width="${stroke}" stroke-linecap="butt"
        stroke-dasharray="0 ${offset} ${l} ${len * 2}" class="gauge-seg" data-l="${l}" data-o="${offset}"><title>${esc(s.label)}</title></path>`;
      offset += l + gap;
      return el;
    })
    .join("");
  const ticks = Array.from({ length: 41 }, (_, i) => {
    const a = Math.PI - (i / 40) * Math.PI;
    const r1 = r + stroke / 2 + 5;
    const r2 = r1 + (i % 10 === 0 ? 6 : 3);
    return `<line x1="${cx + r1 * Math.cos(a)}" y1="${cy - r1 * Math.sin(a)}" x2="${cx + r2 * Math.cos(a)}" y2="${cy - r2 * Math.sin(a)}" stroke="var(--line-strong)" stroke-width="1"/>`;
  }).join("");
  return `<svg viewBox="-14 -14 ${size + 28} ${size / 2 + 22}" role="img" aria-label="${esc(t("chart.gauge"))}">
    ${ticks}
    <path d="${arc}" fill="none" stroke="var(--card-2)" stroke-width="${stroke}"/>
    ${parts}
  </svg>`;
}

/** Donut with 2px gaps; segments [{label, value, color}]. Returns HTML; call bindDonut after insert. */
export function donut(segments, { size = 92, stroke = 14 } = {}) {
  const total = segments.reduce((a, s) => a + Math.max(0, s.value), 0) || 1;
  const r = (size - stroke) / 2;
  const c = 2 * Math.PI * r;
  let off = 0;
  const parts = segments
    .filter((s) => s.value > 0)
    .map((s) => {
      const l = Math.max(0, (s.value / total) * c - 2);
      const p = `<circle cx="${size / 2}" cy="${size / 2}" r="${r}" fill="none" stroke="${s.color}" stroke-width="${stroke}"
        stroke-dasharray="${l} ${c - l}" stroke-dashoffset="${-off}" transform="rotate(-90 ${size / 2} ${size / 2})"
        data-tip="${esc(s.label)}" style="cursor:default"></circle>`;
      off += l + 2;
      return p;
    })
    .join("");
  return `<div class="chart-box" style="width:${size}px;flex:none"><svg viewBox="0 0 ${size} ${size}" width="${size}" height="${size}">${parts}</svg></div>`;
}

/** Hover tooltips for any element with data-tip inside `root`. */
export function bindTips(root) {
  root.querySelectorAll(".chart-box").forEach((box) => {
    if (box.dataset.tipsBound) return;
    box.dataset.tipsBound = "1";
    const tip = tipFor(box);
    box.addEventListener("mousemove", (e) => {
      const t = e.target.closest("[data-tip]");
      if (!t || !box.contains(t)) {
        tip.classList.remove("on");
        return;
      }
      const rb = box.getBoundingClientRect();
      tip.innerHTML = t.dataset.tip;
      tip.style.left = `${e.clientX - rb.left}px`;
      tip.style.top = `${e.clientY - rb.top}px`;
      tip.classList.add("on");
    });
    box.addEventListener("mouseleave", () => tip.classList.remove("on"));
  });
}

/** Tiny sparkline (inline in tables; values are in the adjacent cells). */
export function sparkline(values, { w = 70, h = 20, color = "var(--s1)" } = {}) {
  if (!values || values.length < 2) return `<svg width="${w}" height="${h}"></svg>`;
  const max = Math.max(...values, 1e-9);
  const min = Math.min(...values, 0);
  const span = max - min || 1;
  const pts = values.map((v, i) => `${((i / (values.length - 1)) * (w - 2) + 1).toFixed(1)},${(h - 1 - ((v - min) / span) * (h - 3)).toFixed(1)}`);
  return `<svg width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" aria-hidden="true"><polyline points="${pts.join(" ")}" fill="none" stroke="${color}" stroke-width="1.5" stroke-linejoin="round" stroke-linecap="round"/></svg>`;
}

/**
 * Line chart into `box` (a .chart-box element).
 * series: [{name, points: [[ts, value], ...], color}]; fmt formats values.
 */
export function lineChart(box, series, { height = 160, fmt = (v) => v, yMin, area = true, timeFmt, compact = false } = {}) {
  const all = series.flatMap((s) => s.points);
  if (!all.length) {
    box.innerHTML = `<div class="empty-chart">${esc(t("chart.noHistory"))}</div>`;
    return;
  }
  const W = Math.max(280, box.clientWidth || 600);
  const H = height;
  const pad = { l: 8, r: 8, t: 10, b: compact ? 6 : 20 };
  const xs = all.map((p) => p[0]);
  const ys = all.map((p) => p[1]);
  const x0 = Math.min(...xs), x1 = Math.max(...xs);
  let y0 = yMin ?? Math.min(...ys);
  let y1 = Math.max(...ys);
  if (y1 === y0) { y1 += 1; y0 = Math.max(0, y0 - 1); }
  const yr = y1 - y0;
  y1 += yr * 0.08;
  if (yMin === undefined) y0 = Math.max(0, y0 - yr * 0.08);
  const X = (t) => pad.l + ((t - x0) / (x1 - x0 || 1)) * (W - pad.l - pad.r);
  const Y = (v) => pad.t + (1 - (v - y0) / (y1 - y0)) * (H - pad.t - pad.b);
  const seen = new Set();
  const grid = (compact ? [0, 1] : [0, 0.5, 1]).map((f) => {
    const v = y0 + f * (y1 - y0);
    const label = fmt(v);
    const text = seen.has(label) ? "" : `<text x="${W - pad.r}" y="${Y(v) - 4}" text-anchor="end">${esc(label)}</text>`;
    seen.add(label);
    return `<line x1="${pad.l}" x2="${W - pad.r}" y1="${Y(v)}" y2="${Y(v)}" stroke="var(--line)" stroke-width="1"/>${compact ? "" : text}`;
  }).join("");
  const tf = timeFmt || ((ts) => new Date(ts).toLocaleString(locale(), (x1 - x0) > 2 * 86400e3 ? { day: "numeric", month: "short" } : { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }));
  const xl = compact ? "" : [x0, (x0 + x1) / 2, x1].map((ts, i) => `<text x="${X(ts)}" y="${H - 4}" text-anchor="${["start", "middle", "end"][i]}">${esc(tf(ts))}</text>`).join("");
  const paths = series.map((s, i) => {
    const color = s.color || SERIES[i];
    // Break the line where the collector was not running (gap > 5× the usual step, min 10 min).
    const steps = s.points.slice(1).map((p, j) => p[0] - s.points[j][0]).sort((a, b) => a - b);
    const gapMs = Math.max(600000, 5 * (steps[Math.floor(steps.length / 2)] || 0));
    const d = s.points.map((p, j) => `${j === 0 || p[0] - s.points[j - 1][0] > gapMs ? "M" : "L"}${X(p[0]).toFixed(1)},${Y(p[1]).toFixed(1)}`).join("");
    const last = s.points[s.points.length - 1];
    const fill = area && series.length === 1 && !d.slice(1).includes("M")
      ? `<path d="${d}L${X(last[0])},${Y(y0)}L${X(s.points[0][0])},${Y(y0)}Z" fill="${color}" opacity=".1"/>` : "";
    return `${fill}<path d="${d}" fill="none" stroke="${color}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/>
      <circle cx="${X(last[0])}" cy="${Y(last[1])}" r="4" fill="${color}" stroke="var(--card)" stroke-width="2"/>`;
  }).join("");
  box.innerHTML = `<svg viewBox="0 0 ${W} ${H}" height="${H}" class="axis">${grid}${xl}${paths}
    <line class="xh" y1="${pad.t}" y2="${H - pad.b}" stroke="var(--ink-4)" stroke-width="1" visibility="hidden"/>
    <g class="dots"></g></svg>`;
  const legend = series.length > 1
    ? `<div class="legend">${series.map((s, i) => `<span><i class="sw" style="background:${s.color || SERIES[i]}"></i>${esc(s.name)}</span>`).join("")}</div>` : "";
  if (legend) box.insertAdjacentHTML("beforeend", legend);
  const svg = box.querySelector("svg");
  const xh = svg.querySelector(".xh");
  const dots = svg.querySelector(".dots");
  const tip = tipFor(box);
  svg.addEventListener("mousemove", (e) => {
    const rb = svg.getBoundingClientRect();
    const mx = ((e.clientX - rb.left) / rb.width) * W;
    const at = x0 + ((mx - pad.l) / (W - pad.l - pad.r)) * (x1 - x0);
    let html = `<div style="opacity:.7">${esc(new Date(at).toLocaleString(locale(), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", hourCycle: "h23" }))}</div>`;
    let dotHtml = "";
    let px = mx;
    series.forEach((s, i) => {
      let best = s.points[0];
      for (const p of s.points) if (Math.abs(p[0] - at) < Math.abs(best[0] - at)) best = p;
      px = X(best[0]);
      const color = s.color || SERIES[i];
      dotHtml += `<circle cx="${X(best[0])}" cy="${Y(best[1])}" r="4" fill="${color}" stroke="var(--card)" stroke-width="2"/>`;
      html += `<div><i class="sw" style="background:${color}"></i> ${esc(s.name)}: <b>${esc(fmt(best[1]))}</b></div>`;
    });
    xh.setAttribute("x1", px);
    xh.setAttribute("x2", px);
    xh.setAttribute("visibility", "visible");
    dots.innerHTML = dotHtml;
    tip.innerHTML = html;
    tip.style.left = `${(px / W) * rb.width}px`;
    tip.style.top = `${e.clientY - box.getBoundingClientRect().top}px`;
    tip.classList.add("on");
  });
  svg.addEventListener("mouseleave", () => {
    xh.setAttribute("visibility", "hidden");
    dots.innerHTML = "";
    tip.classList.remove("on");
  });
}

/** Column chart [{label, value, tip}] into `box`; negative values go below a zero baseline. */
export function columns(box, items, { height = 120, fmt = (v) => v, color = "var(--s1)" } = {}) {
  if (!items.length) {
    box.innerHTML = `<div class="empty-chart">${esc(t("chart.needDays"))}</div>`;
    return;
  }
  const W = Math.max(260, box.clientWidth || 500);
  const H = height;
  const pad = { t: 14, b: 18 };
  const max = Math.max(...items.map((i) => i.value), 0);
  const min = Math.min(...items.map((i) => i.value), 0);
  const span = max - min || 1;
  const Y = (v) => pad.t + ((max - v) / span) * (H - pad.t - pad.b);
  const band = W / items.length;
  const bw = Math.min(24, band - 2);
  const bars = items.map((it, i) => {
    const x = i * band + (band - bw) / 2;
    const y = Math.min(Y(it.value), Y(0));
    const h = Math.max(1, Math.abs(Y(it.value) - Y(0)));
    const up = it.value >= 0;
    const r = Math.min(4, h);
    const d = up
      ? `M${x},${y + h}V${y + r}Q${x},${y} ${x + r},${y}H${x + bw - r}Q${x + bw},${y} ${x + bw},${y + r}V${y + h}Z`
      : `M${x},${y}V${y + h - r}Q${x},${y + h} ${x + r},${y + h}H${x + bw - r}Q${x + bw},${y + h} ${x + bw},${y + h - r}V${y}Z`;
    return `<path d="${d}" fill="${color}" data-tip="${esc(it.tip || `${it.label}: ${fmt(it.value)}`)}"/>
      <rect x="${i * band}" y="0" width="${band}" height="${H}" fill="transparent" data-tip="${esc(it.tip || `${it.label}: ${fmt(it.value)}`)}"/>
      ${i === 0 || i === items.length - 1 ? `<text x="${x + bw / 2}" y="${H - 4}" text-anchor="middle">${esc(it.label)}</text>` : ""}`;
  }).join("");
  box.innerHTML = `<svg viewBox="0 0 ${W} ${H}" height="${H}" class="axis"><line x1="0" x2="${W}" y1="${Y(0)}" y2="${Y(0)}" stroke="var(--line-strong)"/>${bars}</svg>`;
  bindTips(box.parentElement || box);
}

/** Horizontal segmented bar (HTML) with 2px gaps; segments [{value, color, label}]. */
export function segbar(segments, { height = 10 } = {}) {
  const total = segments.reduce((a, s) => a + Math.max(0, s.value), 0) || 1;
  return `<div class="chart-box"><div class="segbar" style="height:${height}px">${segments
    .filter((s) => s.value > 0)
    .map((s) => `<i style="flex-grow:${s.value / total};background:${s.color}" data-tip="${esc(s.label)}"></i>`)
    .join("")}</div></div>`;
}

export function svgEl(tag, attrs = {}) {
  const el = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
  return el;
}
