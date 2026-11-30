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
