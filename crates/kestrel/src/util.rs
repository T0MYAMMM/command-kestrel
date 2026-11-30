//! Shared helpers: time, unit formatting (decimal point in English, comma in
//! Indonesian), path conversion and small JSON accessors.

use serde_json::Value;

pub const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
pub const MIB: f64 = 1024.0 * 1024.0;

/// Unix time in milliseconds.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Format bytes as "41.5 GiB" ("41,5 GiB" in Indonesian), binary units.
pub fn fmt_bytes(b: f64) -> String {
    let (v, unit) = if b.abs() >= GIB {
        (b / GIB, "GiB")
    } else if b.abs() >= MIB {
        (b / MIB, "MiB")
    } else if b.abs() >= 1024.0 {
        (b / 1024.0, "KiB")
    } else {
        return format!("{b:.0} B");
    };
    let decimals = if v.abs() >= 100.0 { 0 } else { 1 };
    format!("{} {unit}", fmt_num(v, decimals))
}

/// Format a number with the decimal separator of the current language.
/// Thousands are grouped: "1,024.5" in English, "1.024,5" in Indonesian.
pub fn fmt_num(v: f64, decimals: usize) -> String {
    let s = format!("{:.decimals$}", v.abs());
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let id = crate::i18n::is_id();
    let (group, point) = if id { ('.', ',') } else { (',', '.') };
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(group);
        }
        out.push(c);
    }
    if !frac.is_empty() {
        out.push(point);
        out.push_str(frac);
    }
    if v < 0.0 && out.chars().any(|c| c.is_ascii_digit() && c != '0') {
        out.insert(0, '-');
    }
    out
}

/// Local wall-clock "HH:MM" for a unix-ms timestamp.
#[cfg(windows)]
pub fn local_hhmm(ms: u64) -> String {
    kestrel_win::local_hhmm(ms)
}

/// Local wall-clock "HH:MM" for a unix-ms timestamp.
#[cfg(unix)]
pub fn local_hhmm(ms: u64) -> String {
    let t = (ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&t, &mut tm);
    }
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

/// Convert `C:\a\b` into `/mnt/c/a/b`.
pub fn win_to_wsl(p: &str) -> String {
    let p = p.trim_start_matches(r"\\?\");
    let mut chars = p.chars();
    match (chars.next(), chars.next()) {
        (Some(d), Some(':')) if d.is_ascii_alphabetic() => {
            let rest: String = chars.collect();
            format!("/mnt/{}{}", d.to_ascii_lowercase(), rest.replace('\\', "/"))
        }
        _ => p.replace('\\', "/"),
    }
}

/// Read a u64 at a JSON pointer, accepting floats.
pub fn ju(v: &Value, ptr: &str) -> Option<u64> {
    let x = v.pointer(ptr)?;
    x.as_u64().or_else(|| x.as_f64().map(|f| f.max(0.0) as u64))
}

/// Read an f64 at a JSON pointer.
pub fn jf(v: &Value, ptr: &str) -> Option<f64> {
    v.pointer(ptr)?.as_f64()
}

/// Read a string at a JSON pointer.
pub fn js<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr)?.as_str()
}

/// Parse Docker's human sizes ("1.2GB", "512MB", "0B", "3.4kB") into bytes.
/// Docker uses decimal units.
pub fn parse_docker_size(s: &str) -> Option<u64> {
    let s = s.split_whitespace().next()?.trim();
    let idx = s.find(|c: char| c.is_ascii_alphabetic())?;
    let (num, unit) = s.split_at(idx);
    let n: f64 = num.parse().ok()?;
    let mult = match unit.to_ascii_uppercase().as_str() {
        "B" => 1.0,
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    Some((n * mult) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_format() {
        assert_eq!(fmt_bytes(41.5 * GIB), "41.5 GiB");
        crate::i18n::set("id");
        assert_eq!(fmt_bytes(41.5 * GIB), "41,5 GiB");
        crate::i18n::set("en");
        assert_eq!(fmt_bytes(214.0 * GIB), "214 GiB");
        assert_eq!(fmt_bytes(512.0 * MIB), "512 MiB");
        assert_eq!(fmt_bytes(10.0), "10 B");
        assert_eq!(fmt_bytes(1024.0 * GIB), "1,024 GiB");
    }

    #[test]
    fn thousands_follow_language() {
        crate::i18n::set("en");
        assert_eq!(fmt_num(3032267.0, 0), "3,032,267");
        assert_eq!(fmt_num(-1234.5, 1), "-1,234.5");
        assert_eq!(fmt_num(-0.04, 1), "0.0");
        crate::i18n::set("id");
        assert_eq!(fmt_num(3032267.0, 0), "3.032.267");
        assert_eq!(fmt_num(1234.5, 1), "1.234,5");
        crate::i18n::set("en");
    }

    #[test]
    fn paths() {
        assert_eq!(
            win_to_wsl(r"C:\WSL\kestrel\actions"),
            "/mnt/c/WSL/kestrel/actions"
        );
        assert_eq!(win_to_wsl(r"\\?\C:\Users\x"), "/mnt/c/Users/x");
    }

    #[test]
    fn docker_sizes() {
        assert_eq!(parse_docker_size("1.5GB"), Some(1_500_000_000));
        assert_eq!(parse_docker_size("0B"), Some(0));
        assert_eq!(parse_docker_size("3.2kB"), Some(3200));
        assert_eq!(parse_docker_size("1.2GB (45%)"), Some(1_200_000_000));
    }
}
