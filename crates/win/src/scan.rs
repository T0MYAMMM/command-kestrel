//! On-demand scan of a Windows drive: bytes per category and the largest
//! folders. Reparse points (junctions, symlinks, OneDrive placeholders) are
//! never followed, so nothing is counted twice through a link.

use std::collections::HashMap;
use std::time::Instant;

use serde_json::{json, Value};
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_SPARSE_FILE, FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
};

use crate::storage::compressed_size;
use crate::util::{from_wide, hilo, wide};

/// Category keys (stable API ids) and English names; the daemon translates
/// the keys for the dashboard.
const CATEGORIES: [(&str, &str); 10] = [
    ("windows", "Windows"),
    ("program_files", "Program Files"),
    ("programdata", "ProgramData"),
    ("users", "Users"),
    ("appdata", "AppData"),
    ("temp", "Temp"),
    ("wsl_docker", "WSL & Docker"),
    ("system_files", "System (pagefile/hiberfil)"),
    ("recycle_bin", "Recycle Bin"),
    ("other", "Other"),
];
const MAX_FOLDER_DEPTH: usize = 5;

struct Walker {
    temp_lower: String,
    by_category: [u64; 10],
    folders: HashMap<String, u64>,
    files: u64,
    dirs: u64,
    denied: u64,
    big_files: Vec<(u64, String)>,
}

/// Scan `root` (e.g. "C:\\") and return category totals and top folders.
pub fn scan_drive(root: &str, temp: &str) -> Value {
    let started = Instant::now();
    let mut w = Walker {
        temp_lower: temp.to_lowercase(),
        by_category: [0; 10],
        folders: HashMap::new(),
        files: 0,
        dirs: 0,
        denied: 0,
        big_files: Vec::new(),
    };
    let root = root.trim_end_matches('\\').to_string();
    w.walk(&root, 0, 9);
    let mut folders: Vec<(String, u64)> = w.folders.into_iter().collect();
    folders.sort_by_key(|x| std::cmp::Reverse(x.1));
    let top_folders: Vec<Value> = folders
        .iter()
        .filter(|(p, _)| p.matches('\\').count() >= 2)
        .take(60)
        .map(|(p, b)| json!({"path": p, "bytes": b, "depth": p.matches('\\').count()}))
        .collect();
    w.big_files.sort_by_key(|x| std::cmp::Reverse(x.0));
    json!({
        "root": format!("{root}\\"),
        "categories": CATEGORIES.iter().zip(w.by_category.iter())
            .map(|((k, n), b)| json!({"key": k, "name": n, "bytes": b})).collect::<Vec<_>>(),
        "top_folders": top_folders,
        "big_files": w.big_files.iter().take(25).map(|(b, p)| json!({"path": p, "bytes": b})).collect::<Vec<_>>(),
        "files": w.files,
        "dirs": w.dirs,
        "denied_dirs": w.denied,
        "duration_ms": started.elapsed().as_millis() as u64,
        "note": "Logical file sizes; hard links (e.g. WinSxS) can be counted more than once; folders without access are skipped.",
    })
}

impl Walker {
    /// Recursive walk; returns total bytes below `dir`.
    fn walk(&mut self, dir: &str, depth: usize, inherited: usize) -> u64 {
        self.dirs += 1;
        let pattern = wide(&format!(r"\\?\{dir}\*"));
        let mut fd: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
        let h = unsafe {
            FindFirstFileExW(
                pattern.as_ptr(),
                FindExInfoBasic,
                (&mut fd as *mut WIN32_FIND_DATAW).cast(),
                FindExSearchNameMatch,
                std::ptr::null(),
                FIND_FIRST_EX_LARGE_FETCH,
            )
        };
        if h.is_null() || h as isize == -1 {
            self.denied += 1;
            return 0;
        }
        let mut total = 0u64;
        loop {
            let name = from_wide(&fd.cFileName);
            if name != "." && name != ".." {
                let path = format!(r"{dir}\{name}");
                let attrs = fd.dwFileAttributes;
                if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    // Not followed: junctions/symlinks point at data counted elsewhere.
                } else if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
                    let cat = self.category_for_dir(&path, depth + 1, inherited);
                    total += self.walk(&path, depth + 1, cat);
                } else {
                    let mut size = hilo(fd.nFileSizeHigh, fd.nFileSizeLow);
                    if attrs & (FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_COMPRESSED) != 0 {
                        size = compressed_size(&format!(r"\\?\{path}")).unwrap_or(size);
                    }
                    let cat = self.category_for_file(&path, &name, depth + 1, inherited);
                    self.by_category[cat] += size;
                    self.files += 1;
                    total += size;
                    if size >= 512 * 1024 * 1024 {
                        self.big_files.push((size, path));
                    }
                }
            }
            if unsafe { FindNextFileW(h, &mut fd) } == 0 {
                break;
            }
        }
        unsafe {
            FindClose(h);
        }
        if (1..=MAX_FOLDER_DEPTH).contains(&depth) {
            self.folders.insert(dir.to_string(), total);
        }
        total
    }

    fn category_for_dir(&self, path: &str, depth: usize, inherited: usize) -> usize {
        let lower = path.to_lowercase();
        if lower == self.temp_lower {
            return 5;
        }
        if depth == 1 {
            let top = lower.rsplit('\\').next().unwrap_or("");
            return match top {
                "windows" => 0,
                "program files" | "program files (x86)" => 1,
                "programdata" => 2,
                "users" => 3,
                "$recycle.bin" => 8,
                _ => 9,
            };
        }
        if inherited == 3 && depth == 3 && lower.ends_with(r"\appdata") {
            return 4;
        }
        inherited
    }

    fn category_for_file(&self, _path: &str, name: &str, depth: usize, inherited: usize) -> usize {
        let lower = name.to_lowercase();
        if lower.ends_with(".vhdx") || lower.ends_with(".vhd") {
            return 6;
        }
        if depth == 1
            && matches!(
                lower.as_str(),
                "pagefile.sys" | "hiberfil.sys" | "swapfile.sys"
            )
        {
            return 7;
        }
        inherited
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Tree(PathBuf);

    impl Tree {
        fn new(tag: &str) -> Self {
            let d =
                std::env::temp_dir().join(format!("kestrel-qa-scan-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn put(&self, rel: &str, bytes: usize) {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![7u8; bytes]).unwrap();
        }
        fn root(&self) -> String {
            self.0.to_string_lossy().to_string()
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn category(v: &Value, key: &str) -> u64 {
        v["categories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["key"] == key)
            .map(|c| c["bytes"].as_u64().unwrap())
            .unwrap_or_else(|| panic!("no category {key}"))
    }

    #[test]
    fn sizes_land_in_the_category_of_their_top_level_folder_or_file() {
        let t = Tree::new("cats");
        t.put("Windows/System32/a.dll", 1000);
        t.put("Program Files/App/app.exe", 2000);
        t.put("ProgramData/x/data.bin", 3000);
        t.put("Users/me/Documents/doc.txt", 4000);
        t.put("Users/me/AppData/Local/cache.bin", 5000);
        t.put("Users/me/AppData/Local/Temp/t.tmp", 100);
        t.put("other/stuff.bin", 6000);
        t.put("pagefile.sys", 7000);
        t.put("disk.vhdx", 8000);
        t.put("$Recycle.Bin/r.bin", 9000);
        // Backslashes, like the paths the walker builds.
        let temp = format!(r"{}\Users\me\AppData\Local\Temp", t.root());
        let v = scan_drive(&t.root(), &temp);
        assert_eq!(category(&v, "windows"), 1000);
        assert_eq!(category(&v, "program_files"), 2000);
        assert_eq!(category(&v, "programdata"), 3000);
        assert_eq!(category(&v, "users"), 4000);
        assert_eq!(category(&v, "appdata"), 5000);
        assert_eq!(category(&v, "temp"), 100);
        assert_eq!(category(&v, "other"), 6000);
        assert_eq!(category(&v, "system_files"), 7000);
        assert_eq!(category(&v, "wsl_docker"), 8000);
        assert_eq!(category(&v, "recycle_bin"), 9000);
        assert_eq!(v["files"], 10);
        assert_eq!(v["denied_dirs"], 0);
    }

    #[test]
    fn top_folders_carry_their_total_and_depth() {
        let t = Tree::new("folders");
        t.put("big/a.bin", 3000);
        t.put("big/sub/b.bin", 2000);
        t.put("small/c.bin", 10);
        let v = scan_drive(&t.root(), "");
        let folders = v["top_folders"].as_array().unwrap();
        let size = |suffix: &str| {
            folders
                .iter()
                .find(|f| f["path"].as_str().unwrap().ends_with(suffix))
                .map(|f| f["bytes"].as_u64().unwrap())
        };
        assert_eq!(
            size("\\big"),
            Some(5000),
            "a folder's total includes its subfolders"
        );
        assert_eq!(size("\\big\\sub"), Some(2000));
        assert_eq!(size("\\small"), Some(10));
        // Largest first.
        let bytes: Vec<u64> = folders
            .iter()
            .map(|f| f["bytes"].as_u64().unwrap())
            .collect();
        assert!(bytes.windows(2).all(|w| w[0] >= w[1]), "{bytes:?}");
    }

    #[test]
    fn a_missing_root_is_counted_as_denied_and_scans_nothing() {
        let t = Tree::new("missing");
        let v = scan_drive(&t.0.join("nope").to_string_lossy(), "");
        assert_eq!(v["files"], 0);
        assert_eq!(v["denied_dirs"], 1);
    }

    #[test]
    fn a_trailing_backslash_on_the_root_is_accepted() {
        let t = Tree::new("slash");
        t.put("f.bin", 42);
        let v = scan_drive(&format!("{}\\", t.root()), "");
        assert_eq!(v["files"], 1);
        assert_eq!(category(&v, "other"), 42);
    }
}
