//! On-demand scan of a Unix filesystem (WSL distro, Linux or macOS; one device
//! only): largest folders, node_modules totals and known cache folders. Sizes
//! use allocated blocks (like `du`). Runs at the lowest CPU priority.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Instant;

use serde_json::{json, Value};

const MAX_DEPTH: usize = 5;

/// Known cache folders, relative to $HOME unless absolute.
const CACHE_DIRS: [(&str, &str); 19] = [
    ("pip", ".cache/pip"),
    ("uv", ".cache/uv"),
    ("npm", ".npm"),
    ("pnpm", ".local/share/pnpm"),
    ("yarn", ".cache/yarn"),
    ("cargo registry", ".cargo/registry"),
    ("rustup", ".rustup"),
    ("go build", ".cache/go-build"),
    ("playwright", ".cache/ms-playwright"),
    ("huggingface", ".cache/huggingface"),
    ("torch", ".cache/torch"),
    ("~/.cache (total)", ".cache"),
    ("apt", "/var/cache/apt"),
    ("journal", "/var/log/journal"),
    ("Homebrew", "Library/Caches/Homebrew"),
    ("~/Library/Caches (total)", "Library/Caches"),
    ("Xcode DerivedData", "Library/Developer/Xcode/DerivedData"),
    ("iOS simulators", "Library/Developer/CoreSimulator"),
    (
        "Docker Desktop (macOS)",
        "Library/Containers/com.docker.docker",
    ),
];

struct Walker {
    dev: u64,
    folders: HashMap<String, u64>,
    node_modules: u64,
    node_modules_dirs: u64,
    top_node_modules: Vec<(u64, String)>,
    files: u64,
    denied: u64,
}

/// Scan `root` on its own device. Returns folder sizes, caches and node_modules.
pub fn scan(root: &str) -> Value {
    lower_priority();
    let started = Instant::now();
    let dev = std::fs::metadata(root).map(|m| m.dev()).unwrap_or(0);
    let mut w = Walker {
        dev,
        folders: HashMap::new(),
        node_modules: 0,
        node_modules_dirs: 0,
        top_node_modules: Vec::new(),
        files: 0,
        denied: 0,
    };
    let total = w.walk(Path::new(root), 0, false);
    let home = std::env::var("HOME").unwrap_or_else(|_| "/root".into());
    let caches: Vec<Value> = CACHE_DIRS
        .iter()
        .filter_map(|(label, rel)| {
            let p = if rel.starts_with('/') {
                rel.to_string()
            } else {
                format!("{home}/{rel}")
            };
            let bytes = w
                .folders
                .get(&p)
                .copied()
                .or_else(|| Path::new(&p).exists().then(|| du(Path::new(&p), dev)))?;
            Some(json!({"label": label, "path": p, "bytes": bytes}))
        })
        .collect();
    let mut folders: Vec<(String, u64)> = w.folders.iter().map(|(k, v)| (k.clone(), *v)).collect();
    folders.sort_by_key(|x| std::cmp::Reverse(x.1));
    let home_children: Vec<Value> = {
        let mut v: Vec<(String, u64)> = folders
            .iter()
            .filter(|(p, _)| Path::new(p).parent() == Some(Path::new(&home)))
            .cloned()
            .collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        v.into_iter()
            .take(25)
            .map(|(p, b)| json!({"path": p, "bytes": b}))
            .collect()
    };
    w.top_node_modules.sort_by_key(|x| std::cmp::Reverse(x.0));
    let well_known = [
        "/var/lib/docker",
        "/var/log",
        "/tmp",
        "/usr",
        "/opt",
        "/snap",
        "/root",
    ]
    .iter()
    .filter_map(|p| w.folders.get(*p).map(|b| json!({"path": p, "bytes": b})))
    .collect::<Vec<_>>();
    json!({
        "root": root,
        "total_bytes": total,
        "top_folders": folders.iter().filter(|(p, _)| p.matches('/').count() >= 2).take(60)
            .map(|(p, b)| json!({"path": p, "bytes": b})).collect::<Vec<_>>(),
        "home": home,
        "home_children": home_children,
        "caches": caches,
        "node_modules": {"bytes": w.node_modules, "dirs": w.node_modules_dirs,
            "top": w.top_node_modules.iter().take(15).map(|(b, p)| json!({"path": p, "bytes": b})).collect::<Vec<_>>()},
        "well_known": well_known,
        "files": w.files,
        "denied_dirs": w.denied,
        "duration_ms": started.elapsed().as_millis() as u64,
        "source": format!("walk of {root} (same device, symlinks not followed, st_blocks*512 like du)"),
    })
}

impl Walker {
    fn walk(&mut self, dir: &Path, depth: usize, in_nm: bool) -> u64 {
        let Ok(rd) = std::fs::read_dir(dir) else {
            self.denied += 1;
            return 0;
        };
        let mut total = 0u64;
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.file_type().is_symlink() {
                continue;
            }
            let size = m.blocks() * 512;
            if m.is_dir() {
                if m.dev() != self.dev {
                    continue;
                }
                let name = e.file_name();
                let is_nm = name == "node_modules";
                let sub = self.walk(&e.path(), depth + 1, in_nm || is_nm);
                if is_nm && !in_nm {
                    self.node_modules += sub;
                    self.node_modules_dirs += 1;
                    self.top_node_modules
                        .push((sub, e.path().display().to_string()));
                    if self.top_node_modules.len() > 200 {
                        self.top_node_modules
                            .sort_by_key(|x| std::cmp::Reverse(x.0));
                        self.top_node_modules.truncate(50);
                    }
                }
                total += sub + size;
            } else {
                self.files += 1;
                total += size;
            }
        }
        if (1..=MAX_DEPTH).contains(&depth) {
            self.folders.insert(dir.display().to_string(), total);
        }
        total
    }
}

fn du(p: &Path, dev: u64) -> u64 {
    let mut w = Walker {
        dev,
        folders: HashMap::new(),
        node_modules: 0,
        node_modules_dirs: 0,
        top_node_modules: Vec::new(),
        files: 0,
        denied: 0,
    };
    w.walk(p, MAX_DEPTH + 1, false)
}

/// Lowest CPU priority for this thread (Linux) or process (macOS).
fn lower_priority() {
    #[cfg(target_os = "linux")]
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, 19);
    }
    #[cfg(target_os = "macos")]
    unsafe {
        // Background QoS for this thread: low CPU and I/O priority.
        libc::setpriority(libc::PRIO_DARWIN_THREAD, 0, libc::PRIO_DARWIN_BG);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walker_sums_and_finds_node_modules() {
        let tmp = std::env::temp_dir().join(format!("kestrel-scan-test-{}", std::process::id()));
        let nm = tmp.join("proj/node_modules/pkg");
        std::fs::create_dir_all(&nm).unwrap();
        std::fs::write(nm.join("a.js"), vec![1u8; 10_000]).unwrap();
        std::fs::write(tmp.join("proj/readme"), vec![1u8; 5_000]).unwrap();
        let dev = std::fs::metadata(&tmp).unwrap().dev();
        let mut w = Walker {
            dev,
            folders: HashMap::new(),
            node_modules: 0,
            node_modules_dirs: 0,
            top_node_modules: Vec::new(),
            files: 0,
            denied: 0,
        };
        let total = w.walk(&tmp, 0, false);
        assert!(total >= 15_000);
        assert_eq!(w.node_modules_dirs, 1);
        assert!(w.node_modules >= 10_000);
        assert_eq!(w.files, 2);
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
