//! Widget language. It follows the `lang` field of `/api/desk` and keeps the
//! last value while the dashboard is offline; English until the first poll.

#[cfg(not(test))]
static LANG_ID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(not(test))]
fn load() -> bool {
    LANG_ID.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(not(test))]
fn store(v: bool) {
    LANG_ID.store(v, std::sync::atomic::Ordering::Relaxed)
}

// Tests run in parallel threads; keep the language per thread there.
#[cfg(test)]
thread_local! {
    static LANG_ID: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn load() -> bool {
    LANG_ID.with(|l| l.get())
}

#[cfg(test)]
fn store(v: bool) {
    LANG_ID.with(|l| l.set(v))
}

/// Take the language from a `/api/desk` payload; payloads without a known
/// `lang` leave the current one unchanged.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn update(payload: &serde_json::Value) {
    match payload["lang"].as_str() {
        Some("id") => store(true),
        Some("en") => store(false),
        _ => {}
    }
}

/// True when the widget shows Indonesian.
pub fn is_id() -> bool {
    load()
}

/// Pick the English or Indonesian text.
pub fn t(en: &'static str, id: &'static str) -> &'static str {
    if is_id() {
        id
    } else {
        en
    }
}

/// `tr!("English {}", "Indonesia {}", args...)` formats for the current language.
#[macro_export]
macro_rules! tr {
    ($en:literal, $id:literal $(, $arg:expr)* $(,)?) => {
        if $crate::lang::is_id() {
            format!($id $(, $arg)*)
        } else {
            format!($en $(, $arg)*)
        }
    };
}

/// Display word for an alert level id (`critical`, `watch`, ...).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn level_word(level: &str) -> &str {
    match level {
        "critical" => t("critical", "kritis"),
        "watch" => t("watch", "pantau"),
        "info" => "info",
        "healthy" => t("healthy", "sehat"),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn follows_payload_and_keeps_last() {
        assert!(!is_id(), "English before the first poll");
        update(&json!({"lang": "id"}));
        assert_eq!(t("Open", "Buka"), "Buka");
        update(&json!({"ts": 1}));
        assert!(is_id(), "payload without lang keeps the last value");
        assert_eq!(level_word("watch"), "pantau");
        update(&json!({"lang": "en"}));
        assert_eq!(tr!("{} more", "{} lagi", 2), "2 more");
        assert_eq!(level_word("critical"), "critical");
    }
}
