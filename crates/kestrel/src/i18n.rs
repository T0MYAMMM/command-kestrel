//! Interface language for text the daemon writes (alerts, briefing, actions).
//! English by default; Indonesian on request. The dashboard switches it with
//! `POST /api/settings`, and the choice is stored in SQLite.

#[cfg(not(test))]
static LANG: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(not(test))]
fn load() -> u8 {
    LANG.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(not(test))]
fn store(v: u8) {
    LANG.store(v, std::sync::atomic::Ordering::Relaxed)
}

// Tests run in parallel threads; keep the language per thread there.
#[cfg(test)]
thread_local! {
    static LANG: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn load() -> u8 {
    LANG.with(|l| l.get())
}

#[cfg(test)]
fn store(v: u8) {
    LANG.with(|l| l.set(v))
}

/// Supported language codes.
pub const LANGS: [&str; 2] = ["en", "id"];

/// Set the language; unknown codes are ignored. Returns true when accepted.
pub fn set(code: &str) -> bool {
    match code {
        "en" => store(0),
        "id" => store(1),
        _ => return false,
    }
    true
}

// A per-thread override, so one thread can render text in both languages
// (events store both) without touching the language the dashboard uses.
thread_local! {
    static OVERRIDE: std::cell::Cell<u8> = const { std::cell::Cell::new(u8::MAX) };
}

fn current() -> u8 {
    match OVERRIDE.with(|o| o.get()) {
        u8::MAX => load(),
        v => v,
    }
}

/// Current language code.
pub fn lang() -> &'static str {
    LANGS[current() as usize]
}

/// True when the interface is Indonesian.
pub fn is_id() -> bool {
    current() == 1
}

/// Run `f` with `code` as the language of this thread only.
pub fn with_lang<T>(code: &str, f: impl FnOnce() -> T) -> T {
    let v = if code == "id" { 1 } else { 0 };
    let prev = OVERRIDE.with(|o| o.replace(v));
    let out = f();
    OVERRIDE.with(|o| o.set(prev));
    out
}

/// The text `f` builds, in every language: `{"en": …, "id": …}`.
pub fn both(f: impl Fn() -> String) -> serde_json::Value {
    serde_json::json!({"en": with_lang("en", &f), "id": with_lang("id", &f)})
}

/// Pick the current language from a `{"en", "id"}` object; plain strings pass through.
pub fn pick(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Object(m) => m
            .get(lang())
            .or_else(|| m.get("en"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// `tr!("English {}", "Indonesia {}", args...)` formats the string for the
/// current language. Both strings take the same arguments.
#[macro_export]
macro_rules! tr {
    ($en:literal, $id:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_id() {
            format!($id $(, $arg)*)
        } else {
            format!($en $(, $arg)*)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_and_format() {
        assert!(!set("fr"));
        set("id");
        let n = 3;
        assert_eq!(tr!("{n} alerts", "{n} peringatan"), "3 peringatan");
        set("en");
        assert_eq!(tr!("{} alerts", "{} peringatan", 2), "2 alerts");
    }

    #[test]
    fn both_languages_without_switching() {
        set("en");
        let v = both(|| tr!("Done", "Selesai"));
        assert_eq!(v["en"], "Done");
        assert_eq!(v["id"], "Selesai");
        assert_eq!(lang(), "en");
        assert_eq!(pick(&v), "Done");
        set("id");
        assert_eq!(pick(&v), "Selesai");
        set("en");
    }
}
