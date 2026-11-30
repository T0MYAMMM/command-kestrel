//! GDI drawing of the panel. Opaque ivory card (DWM rounds the corners), so
//! ClearType text stays crisp without per-pixel alpha.

use serde_json::Value;

use crate::lang::{level_word, t};
use windows_sys::Win32::Foundation::{RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::*;

/// Kestrel palette (same tokens as web/styles.css), as COLORREF (0x00BBGGRR).
const fn rgb(hex: u32) -> u32 {
    ((hex & 0xff) << 16) | (hex & 0xff00) | ((hex >> 16) & 0xff)
}
pub const CARD: u32 = rgb(0xfbfaf6);
pub const LINE: u32 = rgb(0xe5e4dc);
const INK: u32 = rgb(0x23261f);
const INK3: u32 = rgb(0x7b8074);
const INK4: u32 = rgb(0xa6aa9f);
const TRACK: u32 = rgb(0xe6e9e1);

fn tone(name: &str) -> u32 {
    match name {
        "s1" => rgb(0x2f332c),
        "s2" => rgb(0x7d8a76),
        "s3" => rgb(0xc9d0c2),
        "critical" => rgb(0xc8553d),
        "watch" => rgb(0xc98a1b),
        "healthy" => rgb(0x3e5c3a),
        _ => INK3,
    }
}

/// (foreground, background, border) for a status pill.
fn pill_colors(level: &str) -> (u32, u32, u32) {
    match level {
        "critical" => (rgb(0xc8553d), rgb(0xf9e3dc), rgb(0xeec2b5)),
        "watch" => (rgb(0x8a5a06), rgb(0xfbefd4), rgb(0xefd8a3)),
        "healthy" => (rgb(0x3e5c3a), rgb(0xe2eadc), rgb(0xc3d3bb)),
        _ => (INK3, rgb(0xf3f2ec), LINE),
    }
}

/// Text colour for a status word (warning uses the darker ink for contrast).
fn level_ink(level: &str) -> u32 {
    match level {
        "watch" => rgb(0x8a5a06),
        l => tone(l),
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// What the widget shows: the last payload plus connection state.
pub struct View<'a> {
    pub data: Option<&'a Value>,
    pub online: bool,
    pub error: Option<&'a str>,
    /// Watchdog status while offline ("menyalakan dashboard…").
    pub note: Option<&'a str>,
}

/// Wraps an HDC with a DPI scale and cached fonts.
pub struct Painter {
    hdc: HDC,
    scale: f32,
    fonts: Vec<(i32, u32, HFONT)>,
}

impl Painter {
    pub fn new(hdc: HDC, dpi: u32) -> Self {
        Self {
            hdc,
            scale: dpi as f32 / 96.0,
            fonts: Vec::new(),
        }
    }

    pub fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn font(&mut self, size: f32, weight: u32) -> HFONT {
        let h = -self.px(size);
        if let Some(f) = self.fonts.iter().find(|f| f.0 == h && f.1 == weight) {
            return f.2;
        }
        let face = wide("Segoe UI Variable Text\0");
        let f = unsafe {
            CreateFontW(
                h,
                0,
                0,
                0,
                weight as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                0,
                face.as_ptr(),
            )
        };
        self.fonts.push((h, weight, f));
        f
    }

    fn rect(&self, l: i32, t: i32, r: i32, b: i32, color: u32) {
        unsafe {
            let br = CreateSolidBrush(color);
            FillRect(
                self.hdc,
                &RECT {
                    left: l,
                    top: t,
                    right: r,
                    bottom: b,
                },
                br,
            );
            DeleteObject(br);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn round(&self, l: i32, t: i32, r: i32, b: i32, radius: i32, fill: u32, border: Option<u32>) {
        unsafe {
            let br = CreateSolidBrush(fill);
            let pen = match border {
                Some(c) => CreatePen(PS_SOLID, 1, c),
                None => GetStockObject(NULL_PEN),
            };
            let ob = SelectObject(self.hdc, br);
            let op = SelectObject(self.hdc, pen);
            // Without a pen GDI leaves the right/bottom edge unpainted.
            let extra = if border.is_none() { 1 } else { 0 };
            RoundRect(self.hdc, l, t, r + extra, b + extra, radius, radius);
            SelectObject(self.hdc, ob);
            SelectObject(self.hdc, op);
            DeleteObject(br);
            if border.is_some() {
                DeleteObject(pen);
            }
        }
    }

    fn dot(&self, cx: i32, cy: i32, r: i32, color: u32) {
        unsafe {
            let br = CreateSolidBrush(color);
            let ob = SelectObject(self.hdc, br);
            let op = SelectObject(self.hdc, GetStockObject(NULL_PEN));
            Ellipse(self.hdc, cx - r, cy - r, cx + r + 1, cy + r + 1);
            SelectObject(self.hdc, ob);
            SelectObject(self.hdc, op);
            DeleteObject(br);
        }
    }

    fn text_width(&mut self, s: &str, size: f32, weight: u32) -> i32 {
        let f = self.font(size, weight);
        let w = wide(s);
        let mut sz = SIZE { cx: 0, cy: 0 };
        unsafe {
            SelectObject(self.hdc, f);
            GetTextExtentPoint32W(self.hdc, w.as_ptr(), w.len() as i32, &mut sz);
        }
        sz.cx
    }

    /// Draw text in a box; returns the height used. `wrap` allows multiple lines.
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        s: &str,
        x: i32,
        y: i32,
        w: i32,
        size: f32,
        weight: u32,
        color: u32,
        flags: u32,
    ) -> i32 {
        let f = self.font(size, weight);
        let mut ws = wide(s);
        let mut r = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + self.px(size * 4.0),
        };
        unsafe {
            SelectObject(self.hdc, f);
            SetBkMode(self.hdc, TRANSPARENT as i32);
            SetTextColor(self.hdc, color);
            let mut calc = r;
            let h = DrawTextW(
                self.hdc,
                ws.as_mut_ptr(),
                ws.len() as i32,
                &mut calc,
                flags | DT_CALCRECT,
            );
            r.bottom = y + h;
            DrawTextW(self.hdc, ws.as_mut_ptr(), ws.len() as i32, &mut r, flags);
            h
        }
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        for f in &self.fonts {
            unsafe {
                DeleteObject(f.2);
            }
        }
    }
}

const ONE: u32 = DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
const RIGHT: u32 = ONE | DT_RIGHT;
const WRAP: u32 = DT_WORDBREAK | DT_NOPREFIX;
const REG: u32 = 400;
const SEMI: u32 = 600;

/// Paint the whole card into `p` at `width` pixels; returns the height needed.
pub fn render(p: &mut Painter, view: &View, width: i32) -> i32 {
    let pad = p.px(18.0);
    let inner = width - 2 * pad;
    let x = pad;
    p.rect(0, 0, width, p.px(2000.0), CARD);
    let mut y = pad;

    // Header: name + status pill.
    let d = view.data;
    let (level, label) = match d {
        Some(d) if view.online => (
            d["status"]["level"].as_str().unwrap_or(""),
            d["status"]["label"].as_str().unwrap_or("").to_string(),
        ),
        Some(_) => ("", "Offline".to_string()),
        None => ("", t("Waiting", "Menunggu").to_string()),
    };
    p.text(
        "Command Center",
        x,
        y + p.px(2.0),
        inner / 2,
        12.0,
        SEMI,
        INK3,
        ONE,
    );
    let pill_h = p.px(22.0);
    let pill_w = p.text_width(&label, 11.5, SEMI) + p.px(30.0);
    let (fg, bg, border) = pill_colors(level);
    let pl = x + inner - pill_w;
    p.round(pl, y, pl + pill_w, y + pill_h, pill_h, bg, Some(border));
    p.dot(pl + p.px(12.0), y + pill_h / 2, p.px(3.5), fg);
    p.text(
        &label,
        pl + p.px(20.0),
        y + p.px(3.5),
        pill_w - p.px(24.0),
        11.5,
        SEMI,
        fg,
        ONE,
    );
    y += pill_h + p.px(12.0);

    let Some(d) = d else {
        y += p.text(
            t(
                "Waiting for data from the dashboard…",
                "Menunggu data dari dashboard…",
            ),
            x,
            y,
            inner,
            15.0,
            SEMI,
            INK,
            WRAP,
        );
        y += p.px(4.0);
        y += p.text(
            view.note.or(view.error).unwrap_or("http://127.0.0.1:8765"),
            x,
            y,
            inner,
            11.0,
            REG,
            INK3,
            WRAP,
        );
        return y + pad;
    };
    let dim = !view.online;
    let ink = if dim { INK3 } else { INK };

    // Headline + counts.
    let headline = d["headline"].as_str().unwrap_or("");
    y += p.text(headline, x, y, inner, 16.0, SEMI, ink, WRAP);
    y += p.px(2.0);
    let counts = d["status"]["counts"].as_str().unwrap_or("");
    y += p.text(counts, x, y, inner, 11.5, REG, INK3, ONE);
    y += p.px(14.0);
    p.rect(x, y, x + inner, y + 1.max(p.px(1.0)), LINE);
    y += p.px(14.0);

    // Metric rows.
    for r in d["rows"].as_array().map(|v| v.as_slice()).unwrap_or(&[]) {
        let rl = r["level"].as_str().unwrap_or("");
        let lab = r["label"].as_str().unwrap_or("");
        let lw = p.text_width(lab, 12.0, SEMI);
        p.text(lab, x, y, inner / 2, 12.0, SEMI, INK3, ONE);
        if matches!(rl, "critical" | "watch") {
            let bx = x + lw + p.px(10.0);
            let cy = y + p.px(8.5);
            let c = if dim { INK4 } else { tone(rl) };
            p.dot(bx + p.px(3.0), cy, p.px(3.0), c);
            p.text(
                rl,
                bx + p.px(10.0),
                y + p.px(0.5),
                p.px(60.0),
                11.0,
                SEMI,
                if dim { INK4 } else { level_ink(rl) },
                ONE,
            );
        }
        p.text(
            r["value"].as_str().unwrap_or(""),
            x + inner / 3,
            y - p.px(1.0),
            inner - inner / 3,
            14.0,
            SEMI,
            ink,
            RIGHT,
        );
        y += p.px(21.0);

        // Bar: track + sequential segments with 2px gaps.
        let bh = p.px(6.0);
        p.round(x, y, x + inner, y + bh, bh, TRACK, None);
        let mut cx = x;
        let gap = p.px(2.0);
        for s in r["segments"]
            .as_array()
            .map(|v| v.as_slice())
            .unwrap_or(&[])
        {
            let w = (s["frac"].as_f64().unwrap_or(0.0) * inner as f64).round() as i32;
            if w < 2 {
                continue;
            }
            let w = w.min(x + inner - cx);
            let col = if dim {
                INK4
            } else {
                tone(s["tone"].as_str().unwrap_or(""))
            };
            p.round(cx, y, cx + w, y + bh, bh, col, None);
            cx += w + gap;
        }
        y += bh + p.px(6.0);
        y += p.text(
            r["sub"].as_str().unwrap_or(""),
            x,
            y,
            inner,
            11.0,
            REG,
            INK3,
            ONE,
        );
        y += p.px(13.0);
    }

    // Further alerts.
    let alerts = d["alerts"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
    if !alerts.is_empty() {
        p.rect(x, y, x + inner, y + 1.max(p.px(1.0)), LINE);
        y += p.px(12.0);
        p.text(
            t("Also needs attention", "Juga perlu perhatian"),
            x,
            y,
            inner,
            11.0,
            SEMI,
            INK3,
            ONE,
        );
        y += p.px(19.0);
        for a in alerts {
            let al = a["level"].as_str().unwrap_or("");
            let word_w = p.px(46.0);
            p.dot(
                x + p.px(3.5),
                y + p.px(8.5),
                p.px(3.5),
                if dim { INK4 } else { tone(al) },
            );
            p.text(
                a["title"].as_str().unwrap_or(""),
                x + p.px(14.0),
                y,
                inner - p.px(14.0) - word_w,
                12.0,
                REG,
                ink,
                ONE,
            );
            p.text(
                level_word(al),
                x + inner - word_w,
                y + p.px(1.0),
                word_w,
                11.0,
                SEMI,
                if dim { INK4 } else { level_ink(al) },
                RIGHT,
            );
            y += p.px(21.0);
        }
        let more = d["more"].as_u64().unwrap_or(0);
        if more > 0 {
            p.text(
                &tr!("+{more} more in the dashboard", "+{more} lagi di dashboard"),
                x + p.px(14.0),
                y,
                inner,
                11.0,
                REG,
                INK3,
                ONE,
            );
            y += p.px(19.0);
        }
        y += p.px(4.0);
    }

    // Footer.
    p.rect(x, y, x + inner, y + 1.max(p.px(1.0)), LINE);
    y += p.px(10.0);
    let time = d["time"].as_str().unwrap_or("—");
    let foot = if view.online {
        tr!(
            "Updated {time} · click to open the dashboard",
            "Diperbarui {time} · klik untuk buka dashboard"
        )
    } else {
        match view.note {
            Some(n) => format!("Offline {time} · {n}"),
            None => tr!(
                "Not connected · last data {time}",
                "Tidak terhubung · data terakhir {time}"
            ),
        }
    };
    y += p.text(&foot, x, y, inner, 11.0, REG, INK4, ONE);
    y + pad - p.px(4.0)
}
