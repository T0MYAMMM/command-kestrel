// Unit tests for the UI's pure helpers (no browser): plural handling and
// the notifications panel's one-row-per-alert folding. Run: make test.
import { test } from "node:test";
import assert from "node:assert/strict";
import { isOne, t } from "../../web/js/i18n.js";
import { foldNotices, pct } from "../../web/js/fmt.js";

test("English counts take the singular for 1", () => {
  assert.equal(t("pr.flagged", { n: 1 }), "1 process flagged");
  assert.equal(t("pr.flagged", { n: 3 }), "3 processes flagged");
  assert.equal(t("pr.count", { n: "1" }), "1 process", "formatted counts too");
  assert.equal(t("badge.fixes", { n: 1 }), "1 suggested fix");
  assert.equal(t("toast.startsInSr", { n: 1 }), "Starts in 1 second. Press Cancel to stop it.");
  assert.equal(t("mv.logical", { n: 0 }), "0 logical processors");
});

test("isOne reads numbers as shown", () => {
  assert.ok(isOne(1) && isOne("1") && isOne("1,0") && isOne("1.0"));
  assert.ok(!isOne(0) && !isOne(11) && !isOne("1.5") && !isOne(undefined) && !isOne(""));
});

test("every English singular has a plural twin and the same placeholders", async () => {
  const src = await import("node:fs").then((fs) => fs.readFileSync(new URL("../../web/js/i18n.js", import.meta.url), "utf8"));
  const en = src.slice(src.indexOf("const en = {"), src.indexOf("const id = {"));
  for (const [, key, text] of en.matchAll(/\n {2}"([\w.]+)\.one": ("(?:[^"\\]|\\.)*")/g)) {
    const plural = en.match(new RegExp(`\\n {2}"${key.replace(/\./g, "\\.")}": ("(?:[^"\\\\]|\\\\.)*")`));
    assert.ok(plural, `${key}.one has no plural`);
    const vars = (s) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).filter((v) => v !== "n").sort().join();
    assert.equal(vars(JSON.parse(text)), vars(JSON.parse(plural[1])), `${key}: same placeholders`);
  }
});

test("notifications fold into one row per alert id", () => {
  const ev = (ts, title, ref, level = "watch", kind = "alert") => ({ ts, title, ref, level, kind });
  const rows = foldNotices([
    ev(500, "CPU area at 93 °C", "cpu-temp"),
    ev(400, "Windows memory down to 14% free", "mem-low", "critical"),
    ev(300, "CPU area at 91 °C", "cpu-temp"),
    ev(250, "Windows memory down to 15% free", "mem-low"),
    // An old row without an id: same title shape as a row that has one.
    ev(200, "Windows memory down to 12% free", null),
    ev(100, "CPU area at 92 °C", "cpu-temp"),
    ev(90, "Failed: SSD health check", null, "watch", "scan"),
  ]);
  assert.equal(rows.length, 3, "cpu-temp, mem-low, the scan");
  const cpu = rows.find((r) => r.key === "alert|cpu-temp");
  assert.equal(cpu.n, 3);
  assert.equal(cpu.e.title, "CPU area at 93 °C", "latest text");
  assert.equal(cpu.first, 100, "since the first one");
  const mem = rows.find((r) => r.key === "alert|mem-low");
  assert.equal(mem.n, 3, "levels and old rows fold too");
  assert.equal(mem.e.level, "critical", "latest level");
});

test("values that round to zero never print as -0", () => {
  assert.equal(pct(-0.01), "0.0%");
  assert.equal(pct(-0.04, 1), "0.0%");
  assert.equal(pct(-0.06, 1), "-0.1%");
  assert.equal(pct(12.34), "12.3%");
});
