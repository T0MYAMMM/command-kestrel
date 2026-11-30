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

/// Current language code.
pub fn lang() -> &'static str {
    LANGS[load() as usize]
}

/// True when the interface is Indonesian.
pub fn is_id() -> bool {
    load() == 1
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
}
