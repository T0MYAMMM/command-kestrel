// Unit tests for the UI's formatting, escaping and translation helpers (no
// browser). Run: make test.
import { test, afterEach } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";

// setLang() sets <html lang>; a stub is enough outside a browser.
globalThis.document = { documentElement: {} };
const { setLang, t } = await import("../../web/js/i18n.js");
const f = await import("../../web/js/fmt.js");

const NB = " ";
const NOW = 1_000_000_000_000;
const web = new URL("../../web/js/", import.meta.url);
const i18nSrc = readFileSync(new URL("i18n.js", web), "utf8");

afterEach(() => setLang("en"));

/** { key: text } of one language block in i18n.js. */
function dict(name, next) {
  const block = i18nSrc.slice(i18nSrc.indexOf(`const ${name} = {`), next ? i18nSrc.indexOf(`const ${next} = {`) : undefined);
  return Object.fromEntries([...block.matchAll(/\n {2}"([\w.]+)": ("(?:[^"\\]|\\.)*")/g)].map(([, k, v]) => [k, JSON.parse(v)]));
}
const en = dict("en", "id");
const id = dict("id", "DICT");
const vars = (s) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join();
const tags = (s) => [...s.matchAll(/<\/?([a-z]+)/g)].map((m) => m[1]).sort().join();

test("esc escapes the five HTML characters and empty values", () => {
  assert.equal(f.esc(`<a href="x" title='y'>&</a>`), "&lt;a href=&quot;x&quot; title=&#39;y&#39;&gt;&amp;&lt;/a&gt;");
  assert.equal(f.esc(null), "");
  assert.equal(f.esc(undefined), "");
  assert.equal(f.esc(42), "42");
});

test("prose escapes and keeps a number with its unit", () => {
  assert.equal(f.prose("36.8 GiB <img onerror=x>"), `36.8${NB}GiB &lt;img onerror=x&gt;`);
  assert.equal(f.prose("CPU at 91 °C for 16 h"), `CPU at 91${NB}°C for 16${NB}h`);
  assert.equal(f.prose("3 Gigs"), "3 Gigs", "no unit, no change");
});

test("th escapes values but keeps the translation's markup and raw parts", () => {
  const out = f.th("toast.running", { title: "<script>x</script>" });
  assert.equal(out, "<b>&lt;script&gt;x&lt;/script&gt;</b> is running. The result shows up in the Log.");
  const kept = f.th("toast.startsIn", { title: "a&b", count: '<span class="count">5 s</span>' }, ["count"]);
  assert.equal(kept, '<b>a&amp;b</b> starts in <span class="count">5 s</span>');
});

test("translations with markup are only filled through th()", () => {
  const marked = Object.keys(en).filter((k) => /<[a-z/]/.test(en[k]) && /\{\w+\}/.test(en[k]));
  assert.ok(marked.length > 0);
  for (const file of readdirSync(web).filter((n) => n.endsWith(".js") && n !== "i18n.js")) {
    const src = readFileSync(new URL(file, web), "utf8");
    for (const k of marked) {
      const base = k.replace(/\.one$/, "");
      assert.ok(!new RegExp(`\\bt\\(\\s*"${base.replace(/\./g, "\\.")}"`).test(src), `${file}: "${base}" has markup; use th()`);
    }
  }
});

test("English and Indonesian have the same keys (singular .one forms aside)", () => {
  const base = (d) => Object.keys(d).filter((k) => !k.endsWith(".one")).sort();
  assert.deepEqual(base(id), base(en));
  for (const k of Object.keys(id).filter((k) => k.endsWith(".one"))) assert.ok(k in en, `${k} only in Indonesian`);
});

test("English and Indonesian texts share placeholders and markup", () => {
  for (const k of Object.keys(id).filter((k) => !k.endsWith(".one"))) {
    assert.equal(vars(id[k]), vars(en[k]), `${k}: placeholders`);
    assert.equal(tags(id[k]), tags(en[k]), `${k}: markup`);
  }
});

test("bytes use binary units with a no-break space", () => {
  assert.equal(f.bytes(0), `0${NB}B`);
  assert.equal(f.bytes(1536), `1.5${NB}KiB`);
  assert.equal(f.bytes(5 * f.GIB), `5.0${NB}GiB`);
  assert.equal(f.bytes(150 * f.GIB), `150${NB}GiB`, "no decimal from 100 up");
  assert.equal(f.bytes(2 * f.GIB, "MiB"), `2,048${NB}MiB`);
  assert.equal(f.bytes(null), "n/a");
});

test("numbers follow the language's decimal mark", () => {
  assert.equal(f.num(1.5), "1.5");
  assert.equal(f.pct(12.345), "12.3%");
  setLang("id");
  assert.equal(f.num(1.5), "1,5");
  assert.equal(f.bytes(5 * f.GIB), `5,0${NB}GiB`);
  assert.equal(f.na(), "t/a");
});

test("relative times in both languages", () => {
  assert.equal(f.ago(NOW - 30e3, NOW), `30${NB}s ago`);
  assert.equal(f.ago(NOW - 5 * 60e3, NOW), `5${NB}min ago`);
  assert.equal(f.ago(NOW - 3 * 3600e3, NOW), `3${NB}h ago`);
  assert.equal(f.ago(NOW - 3 * 86400e3, NOW), `3${NB}d ago`);
  assert.equal(f.ago(0, NOW), "never");
  assert.equal(f.inFuture(NOW + 5 * 60e3, NOW), `in 5${NB}min`);
  assert.equal(f.inFuture(NOW - 1, NOW), "within a minute");
  setLang("id");
  assert.equal(f.ago(NOW - 5 * 60e3, NOW), `5${NB}mnt lalu`);
  assert.equal(f.inFuture(NOW + 5 * 60e3, NOW), `5${NB}mnt lagi`);
});

test("durations are compact", () => {
  assert.equal(f.duration(90061), "1d 1h");
  assert.equal(f.duration(7500), "2h 5m");
  assert.equal(f.duration(420), "7m");
  assert.equal(f.duration(40), "40s");
  assert.equal(f.duration(null), "n/a");
});

test("t falls back to English, then the key, and leaves unknown placeholders", () => {
  setLang("id");
  assert.equal(t("no.such.key"), "no.such.key");
  assert.equal(t("toast.running", {}), t("toast.running"));
  assert.match(t("toast.running", {}), /\{title\}/);
});

test("small text helpers", () => {
  assert.equal(f.capFirst("abc"), "Abc");
  assert.equal(f.capFirst(""), "");
  assert.equal(f.archName("x86_64"), "x64");
  assert.equal(f.archName("aarch64"), "ARM64");
  assert.equal(f.archName("riscv64"), "riscv64");
  assert.equal(f.src("a\"b", 5), 'data-src="a&quot;b" data-ts="5"');
});
