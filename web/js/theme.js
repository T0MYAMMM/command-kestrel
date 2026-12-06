// Apply the saved light/dark choice before the first paint (a classic script
// in <head>, so a pinned theme never flashes the other one). No saved choice,
// or "system": the page follows prefers-color-scheme. app.js owns the toggle.
(function () {
  try {
    const mode = JSON.parse(localStorage.getItem("kestrel.theme"));
    if (mode === "light" || mode === "dark") document.documentElement.dataset.theme = mode;
  } catch {
    /* storage unavailable or not JSON: follow the system */
  }
})();
