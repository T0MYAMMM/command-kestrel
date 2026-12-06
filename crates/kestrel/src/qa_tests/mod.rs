//! Cross-module regression tests owned by QA. They build a real `Ctx` (the one
//! the daemon builds) on a temp database, so they live inside the crate: the
//! daemon is a binary and its modules are not reachable from `tests/`.
//! Black-box tests of the running binary are in `crates/kestrel/tests/`.

mod approval_flow;
mod platform_names;

use std::path::PathBuf;
use std::sync::Arc;

use crate::config::Config;
use crate::ctx::Ctx;
use crate::platform::Mode;

/// A temp folder, removed on drop.
pub(crate) struct Tmp(pub PathBuf);

impl Tmp {
    pub fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kestrel-qa-unit-{}-{tag}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The daemon's own `Ctx` on a temp database. `extra` TOML is appended right
/// after the `[paths]` database line: extra `[paths]` keys first, then other tables.
pub(crate) fn ctx(tmp: &Tmp, mode: Mode, extra: &str) -> Arc<Ctx> {
    let text = format!(
        "[paths]\ndb = \"{}\"\n{extra}\n",
        tmp.0.join("test.db").display()
    );
    let cfg: Config = toml::from_str(&text).expect("test config");
    crate::build_ctx(cfg, mode).expect("build ctx")
}
