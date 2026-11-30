import { levelClass } from "./i18n.js";

// Inline SVG icons (stroke = currentColor). Status icons always pair with a label.

const s = (body, vb = 24) =>
  `<svg viewBox="0 0 ${vb} ${vb}" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;

export const icon = {
  critical: s('<path d="M12 8v5"/><path d="M12 16.5v.5"/><path d="M10.3 3.6 2.4 17.4A2 2 0 0 0 4.1 20.4h15.8a2 2 0 0 0 1.7-3L13.7 3.6a2 2 0 0 0-3.4 0z"/>'),
  watch: s('<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>'),
  info: s('<circle cx="12" cy="12" r="9"/><path d="M12 11v5"/><path d="M12 8h.01"/>'),
  healthy: s('<circle cx="12" cy="12" r="9"/><path d="m8 12 3 3 5-6"/>'),
  arrow: s('<path d="M7 17 17 7"/><path d="M9 7h8v8"/>'),
  bell: s('<path d="M6 8a6 6 0 1 1 12 0c0 7 3 8 3 8H3s3-1 3-8"/><path d="M10.3 21a1.9 1.9 0 0 0 3.4 0"/>'),
  search: s('<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>'),
  spark: s('<path d="M12 3v4M12 17v4M3 12h4M17 12h4M6 6l2.5 2.5M15.5 15.5 18 18M6 18l2.5-2.5M15.5 8.5 18 6"/>'),
  disk: s('<ellipse cx="12" cy="6" rx="8" ry="3"/><path d="M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6"/><path d="M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>'),
  chip: s('<rect x="6" y="6" width="12" height="12" rx="2"/><path d="M9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4"/>'),
  battery: s('<rect x="2" y="7" width="17" height="10" rx="2"/><path d="M22 11v2"/><path d="M6 10v4M10 10v4"/>'),
  play: s('<path d="M7 5v14l11-7z"/>'),
  doc: s('<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>'),
  shield: s('<path d="M12 3 4 6v6c0 5 3.5 8 8 9 4.5-1 8-4 8-9V6z"/>'),
  refresh: s('<path d="M20 11A8 8 0 0 0 6.3 6.3L4 8.6"/><path d="M4 4v4.6h4.6"/><path d="M4 13a8 8 0 0 0 13.7 4.7L20 15.4"/><path d="M20 20v-4.6h-4.6"/>'),
  docker: s('<path d="M3 13h16a3 3 0 0 0 2.5-1.5C21 14 18 19 12 19 6 19 3.5 16 3 13z"/><path d="M6 13V9h3v4M9 13V9h3v4M12 13V9h3v4M9 9V6h3v3"/>'),
  win: s('<path d="M3 5.5 10 4.5v7H3zM12 4.2 21 3v8.5h-9zM3 13h7v6.5L3 18.5zM12 13h9v8l-9-1.2z"/>'),
  linux: s('<path d="M12 3c-2.5 0-3.5 2.5-3.5 5 0 1.5-.5 3-2 5-1.5 2-2 4-1 5.5S9 20 12 20s5.5-.5 6.5-1.5-.5-3.5-2-5.5-2-3.5-2-5c0-2.5-1-5-3.5-5z"/><circle cx="10.5" cy="8" r=".6"/><circle cx="13.5" cy="8" r=".6"/>'),
  undo: s('<path d="M9 14 4 9l5-5"/><path d="M4 9h10a6 6 0 0 1 0 12h-3"/>'),
  close: s('<path d="M6 6l12 12M18 6 6 18"/>'),
  clock: s('<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>'),
  scan: s('<path d="M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2"/><path d="M7 12h10"/>'),
};

export function statusIcon(level) {
  return icon[levelClass(level)];
}
