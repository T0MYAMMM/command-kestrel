//! Storage facts from the Windows side: volumes, WSL distro registry entries,
//! virtual disk files (host size, sparse flag, virtual size from the VHDX
//! header), swap.vhdx files, system files and the Recycle Bin.

use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{ERROR_SHARING_VIOLATION, GENERIC_READ};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FindClose, FindFirstFileW, GetCompressedFileSizeW, GetDiskFreeSpaceExW,
    GetDriveTypeW, GetLogicalDrives, GetTempPathW, GetVolumeInformationW,
    FILE_ATTRIBUTE_SPARSE_FILE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING, WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};

use crate::util::{from_wide, hilo, last_error, wide, Handle};

const LXSS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";

/// Everything the 60-second storage tick needs.
pub fn slow_snapshot() -> Value {
    let user_profile = std::env::var("USERPROFILE").unwrap_or_default();
    let local_appdata = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let temp = temp_dir();
    let wslconfig_path = format!(r"{user_profile}\.wslconfig");
    let wslconfig = std::fs::read_to_string(&wslconfig_path).ok();
    let docker_disks = list_files_with_ext(&format!(r"{local_appdata}\Docker\wsl\disk"), "vhdx")
        .into_iter()
        .chain(list_files_with_ext(
            &format!(r"{local_appdata}\Docker\wsl\main"),
            "vhdx",
        ))
        .map(|p| vdisk_json(&p))
        .collect::<Vec<_>>();
    let system_files: Vec<Value> = ["pagefile.sys", "hiberfil.sys", "swapfile.sys"]
        .iter()
        .map(|f| {
            let p = format!(r"C:\{f}");
            json!({"name": f, "path": p, "bytes": find_size(&p).map(|(s, _)| s)})
        })
        .collect();
    json!({
        "volumes": volumes(),
        "distros": distros(),
        "docker_disks": docker_disks,
        "swap_files": swap_files(&temp),
        "system_files": system_files,
        "recycle_bin": recycle_bin(),
        "paths": {"user_profile": user_profile, "local_appdata": local_appdata, "temp": temp},
        "wslconfig": {"path": wslconfig_path, "exists": wslconfig.is_some(), "content": wslconfig},
    })
}

/// Fixed and removable volumes with capacity and free space.
pub fn volumes() -> Vec<Value> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let w = wide(&root);
        let kind = unsafe { GetDriveTypeW(w.as_ptr()) };
        let kind_name = match kind {
            2 => "removable",
            3 => "fixed",
            4 => "network",
            5 => "cdrom",
            6 => "ramdisk",
            _ => "unknown",
        };
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, &mut free) };
        if ok == 0 || total == 0 {
            continue;
        }
        let mut label = [0u16; 261];
        let mut fs = [0u16; 261];
        unsafe {
            GetVolumeInformationW(
                w.as_ptr(),
                label.as_mut_ptr(),
                261,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs.as_mut_ptr(),
                261,
            );
        }
        out.push(json!({
            "letter": letter.to_string(),
            "label": from_wide(&label),
            "fs": from_wide(&fs),
            "kind": kind_name,
            "total": total,
            "free": free,
            "available": avail,
            "used": total - free,
        }));
    }
    out
}

/// WSL distributions from HKCU\...\Lxss with their virtual disk facts.
pub fn distros() -> Value {
    let mut root: HKEY = std::ptr::null_mut();
    let key = wide(LXSS_KEY);
    let st = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_READ, &mut root) };
    if st != 0 {
        return json!({"error": format!("RegOpenKeyEx Lxss: {st}"), "items": []});
    }
    let default = reg_sz(root, "", "DefaultDistribution");
    let mut items = Vec::new();
    for idx in 0.. {
        let mut name = [0u16; 256];
        let mut len = 256u32;
        let st = unsafe {
            RegEnumKeyExW(
                root,
                idx,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if st != 0 {
            break;
        }
        let guid = from_wide(&name);
        let dname = reg_sz(root, &guid, "DistributionName").unwrap_or_default();
        let base = reg_sz(root, &guid, "BasePath").unwrap_or_default();
        let base_clean = base.trim_start_matches(r"\\?\").to_string();
        let vhd_name = reg_sz(root, &guid, "VhdFileName").unwrap_or_else(|| "ext4.vhdx".into());
        let vhd_path = format!(r"{base_clean}\{vhd_name}");
        items.push(json!({
            "guid": guid,
            "name": dname,
            "base_path": base_clean,
            "version": reg_dword(root, &guid, "Version"),
            "flags": reg_dword(root, &guid, "Flags"),
            "is_default": default.as_deref() == Some(guid.as_str()),
            "vhd": vdisk_json(&vhd_path),
            "source": format!(r"HKCU\{LXSS_KEY}\{guid}"),
        }));
    }
    unsafe {
        RegCloseKey(root);
    }
    json!({"items": items})
}

/// Facts about one virtual disk file.
pub fn vdisk_json(path: &str) -> Value {
    match find_size(path) {
        None => json!({"path": path, "exists": false}),
        Some((size, attrs)) => {
            let sparse = attrs & FILE_ATTRIBUTE_SPARSE_FILE != 0;
            let on_disk = compressed_size(path).unwrap_or(size);
            let (virtual_size, vs_error) = match vhdx_virtual_size(path) {
                Ok(v) => (Some(v), None),
                Err(e) => (None, Some(e)),
            };
            json!({
                "path": path,
                "exists": true,
                "file_bytes": size,
                "host_bytes": on_disk,
                "sparse": sparse,
                "virtual_bytes": virtual_size,
                "virtual_error": vs_error,
            })
        }
    }
}

/// Size and attributes read from the directory entry (works on locked files).
pub fn find_size(path: &str) -> Option<(u64, u32)> {
    let w = wide(path);
    let mut fd: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let h = unsafe { FindFirstFileW(w.as_ptr(), &mut fd) };
    if h.is_null() || h as isize == -1 {
        return None;
    }
    unsafe {
        FindClose(h);
    }
    Some((hilo(fd.nFileSizeHigh, fd.nFileSizeLow), fd.dwFileAttributes))
}

/// Allocated size on disk (differs from file size for sparse/compressed files).
pub fn compressed_size(path: &str) -> Option<u64> {
    let w = wide(path);
    let mut high = 0u32;
    let low = unsafe { GetCompressedFileSizeW(w.as_ptr(), &mut high) };
    if low == u32::MAX && last_error() != 0 {
        return None;
    }
    Some(hilo(high, low))
}

/// Read the "Virtual Disk Size" item from a VHDX metadata region.
pub fn vhdx_virtual_size(path: &str) -> Result<u64, String> {
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(path)
        .map_err(|e| format!("open: {e}"))?;
    let mut sig = [0u8; 8];
    f.read_exact(&mut sig).map_err(|e| e.to_string())?;
    if &sig != b"vhdxfile" {
        return Err("not a VHDX file".into());
    }
    let metadata_guid = guid_bytes(
        0x8B7C_A206,
        0x4790,
        0x4B9A,
        [0xB8, 0xFE, 0x57, 0x5F, 0x05, 0x0F, 0x88, 0x6E],
    );
    let vsize_guid = guid_bytes(
        0x2FA5_4224,
        0xCD1B,
        0x4876,
        [0xB2, 0x11, 0x5D, 0xBE, 0xD8, 0x3B, 0xF4, 0xB8],
    );
    let mut region = vec![0u8; 64 * 1024];
    f.seek(SeekFrom::Start(192 * 1024))
        .map_err(|e| e.to_string())?;
    f.read_exact(&mut region).map_err(|e| e.to_string())?;
    if &region[0..4] != b"regi" {
        return Err("region table signature missing".into());
    }
    let count = u32::from_le_bytes(region[8..12].try_into().unwrap()) as usize;
    let mut meta_offset = None;
    for i in 0..count.min(2047) {
        let e = &region[16 + i * 32..16 + (i + 1) * 32];
        if e[0..16] == metadata_guid {
            meta_offset = Some(u64::from_le_bytes(e[16..24].try_into().unwrap()));
        }
    }
    let meta_offset = meta_offset.ok_or("metadata region not found")?;
    let mut table = vec![0u8; 64 * 1024];
    f.seek(SeekFrom::Start(meta_offset))
        .map_err(|e| e.to_string())?;
    f.read_exact(&mut table).map_err(|e| e.to_string())?;
    if &table[0..8] != b"metadata" {
        return Err("metadata table signature missing".into());
    }
    let entries = u16::from_le_bytes(table[10..12].try_into().unwrap()) as usize;
    for i in 0..entries.min(2047) {
        let e = &table[32 + i * 32..32 + (i + 1) * 32];
        if e[0..16] == vsize_guid {
            let off = u32::from_le_bytes(e[16..20].try_into().unwrap()) as u64;
            let mut v = [0u8; 8];
            f.seek(SeekFrom::Start(meta_offset + off))
                .map_err(|e| e.to_string())?;
            f.read_exact(&mut v).map_err(|e| e.to_string())?;
            return Ok(u64::from_le_bytes(v));
        }
    }
    Err("virtual size item not found".into())
}

fn guid_bytes(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[0..4].copy_from_slice(&d1.to_le_bytes());
    b[4..6].copy_from_slice(&d2.to_le_bytes());
    b[6..8].copy_from_slice(&d3.to_le_bytes());
    b[8..16].copy_from_slice(&d4);
    b
}

/// swap.vhdx files under %TEMP%\<GUID>\ and whether each is in use.
pub fn swap_files(temp: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(temp) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path().join("swap.vhdx");
        let ps = p.to_string_lossy().to_string();
        if let Some((size, _)) = find_size(&ps) {
            out.push(json!({
                "path": ps,
                "bytes": size,
                "in_use": file_in_use(&ps),
                "modified_ms": entry.metadata().ok().and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64),
            }));
        }
    }
    out
}

/// True when another process holds the file open (exclusive open fails).
pub fn file_in_use(path: &str) -> bool {
    let w = wide(path);
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            GENERIC_READ,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    match Handle::new(h) {
        Some(_closed_on_drop) => false,
        None => last_error() == ERROR_SHARING_VIOLATION,
    }
}

fn recycle_bin() -> Value {
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    let hr = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
    if hr != 0 {
        return json!({"error": format!("SHQueryRecycleBin 0x{:08X}", hr as u32)});
    }
    json!({"bytes": info.i64Size, "items": info.i64NumItems})
}

/// %TEMP% without the trailing backslash.
pub fn temp_dir() -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetTempPathW(512, buf.as_mut_ptr()) } as usize;
    String::from_utf16_lossy(&buf[..n.min(512)])
        .trim_end_matches('\\')
        .to_string()
}

fn list_files_with_ext(dir: &str, ext: &str) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)))
                .map(|p| p.to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn reg_sz(root: HKEY, sub: &str, value: &str) -> Option<String> {
    let sub_w = wide(sub);
    let val_w = wide(value);
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let st = unsafe {
        RegGetValueW(
            root,
            if sub.is_empty() {
                std::ptr::null()
            } else {
                sub_w.as_ptr()
            },
            val_w.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (st == 0).then(|| from_wide(&buf))
}

fn reg_dword(root: HKEY, sub: &str, value: &str) -> Option<u32> {
    let sub_w = wide(sub);
    let val_w = wide(value);
    let mut v = 0u32;
    let mut size = 4u32;
    let st = unsafe {
        RegGetValueW(
            root,
            sub_w.as_ptr(),
            val_w.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut v as *mut u32).cast(),
            &mut size,
        )
    };
    (st == 0).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::{Path, PathBuf};

    struct Tmp(PathBuf);

    impl Tmp {
        fn new(tag: &str) -> Self {
            let d =
                std::env::temp_dir().join(format!("kestrel-qa-win-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn file(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().to_string()
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const METADATA_GUID: [u8; 16] = [
        0x06, 0xA2, 0x7C, 0x8B, 0x90, 0x47, 0x9A, 0x4B, 0xB8, 0xFE, 0x57, 0x5F, 0x05, 0x0F, 0x88,
        0x6E,
    ];
    const VSIZE_GUID: [u8; 16] = [
        0x24, 0x42, 0xA5, 0x2F, 0x1B, 0xCD, 0x76, 0x48, 0xB2, 0x11, 0x5D, 0xBE, 0xD8, 0x3B, 0xF4,
        0xB8,
    ];

    #[test]
    fn guid_bytes_uses_the_mixed_endian_layout_of_the_vhdx_spec() {
        assert_eq!(
            guid_bytes(
                0x8B7C_A206,
                0x4790,
                0x4B9A,
                [0xB8, 0xFE, 0x57, 0x5F, 0x05, 0x0F, 0x88, 0x6E]
            ),
            METADATA_GUID
        );
        assert_eq!(
            guid_bytes(
                0x2FA5_4224,
                0xCD1B,
                0x4876,
                [0xB2, 0x11, 0x5D, 0xBE, 0xD8, 0x3B, 0xF4, 0xB8]
            ),
            VSIZE_GUID
        );
    }

    /// A VHDX file with only what the reader looks at: the signature, a region
    /// table at 192 KiB pointing at a metadata table, and the virtual size item.
    fn vhdx(virtual_size: u64, with_region: bool, with_vsize: bool) -> Vec<u8> {
        let meta_off: u64 = 256 * 1024;
        let mut f = vec![0u8; (meta_off + 128 * 1024) as usize];
        f[..8].copy_from_slice(b"vhdxfile");
        let r = 192 * 1024;
        f[r..r + 4].copy_from_slice(b"regi");
        f[r + 8..r + 12].copy_from_slice(&1u32.to_le_bytes());
        if with_region {
            f[r + 16..r + 32].copy_from_slice(&METADATA_GUID);
            f[r + 32..r + 40].copy_from_slice(&meta_off.to_le_bytes());
        }
        let m = meta_off as usize;
        f[m..m + 8].copy_from_slice(b"metadata");
        f[m + 10..m + 12].copy_from_slice(&1u16.to_le_bytes());
        if with_vsize {
            f[m + 32..m + 48].copy_from_slice(&VSIZE_GUID);
            f[m + 48..m + 52].copy_from_slice(&(64 * 1024u32).to_le_bytes());
            let v = m + 64 * 1024;
            f[v..v + 8].copy_from_slice(&virtual_size.to_le_bytes());
        }
        f
    }

    fn write(tmp: &Tmp, name: &str, bytes: &[u8]) -> String {
        let p = tmp.file(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn vhdx_virtual_size_reads_the_size_from_the_metadata_region() {
        let tmp = Tmp::new("vhdx");
        let tib = 1u64 << 40;
        assert_eq!(
            vhdx_virtual_size(&write(&tmp, "a.vhdx", &vhdx(tib, true, true))),
            Ok(tib)
        );
        assert_eq!(
            vhdx_virtual_size(&write(&tmp, "b.vhdx", &vhdx(1, true, true))),
            Ok(1)
        );
    }

    #[test]
    fn vhdx_virtual_size_explains_each_way_a_file_can_be_wrong() {
        let tmp = Tmp::new("vhdx-bad");
        let err =
            |name: &str, bytes: &[u8]| vhdx_virtual_size(&write(&tmp, name, bytes)).unwrap_err();
        assert_eq!(err("notvhdx", &vec![0u8; 400_000]), "not a VHDX file");
        assert_eq!(
            err("nometa", &vhdx(1, false, true)),
            "metadata region not found"
        );
        assert_eq!(
            err("novsize", &vhdx(1, true, false)),
            "virtual size item not found"
        );
        let mut bad_region = vhdx(1, true, true);
        bad_region[192 * 1024] = b'x';
        assert_eq!(
            err("noregion", &bad_region),
            "region table signature missing"
        );
        let mut bad_meta = vhdx(1, true, true);
        bad_meta[256 * 1024] = b'x';
        assert_eq!(
            err("nomtable", &bad_meta),
            "metadata table signature missing"
        );
        // Truncated right after the signature, and empty: errors, not panics.
        assert!(!err("short", b"vhdxfile").is_empty());
        assert!(!err("empty", b"").is_empty());
        assert!(vhdx_virtual_size(&tmp.file("missing.vhdx"))
            .unwrap_err()
            .starts_with("open:"));
    }

    #[test]
    fn a_huge_region_count_is_capped_not_trusted() {
        let tmp = Tmp::new("vhdx-count");
        let mut f = vhdx(1, true, true);
        let r = 192 * 1024;
        f[r + 8..r + 12].copy_from_slice(&u32::MAX.to_le_bytes());
        // The one real entry is still found; no read past the table.
        assert_eq!(vhdx_virtual_size(&write(&tmp, "c.vhdx", &f)), Ok(1));
    }

    #[test]
    fn swap_files_lists_only_folders_that_hold_a_swap_vhdx() {
        let tmp = Tmp::new("swap");
        std::fs::create_dir_all(tmp.0.join("GUID-A")).unwrap();
        std::fs::create_dir_all(tmp.0.join("GUID-B")).unwrap();
        std::fs::write(tmp.0.join("GUID-A").join("swap.vhdx"), vec![0u8; 4096]).unwrap();
        std::fs::write(tmp.0.join("GUID-B").join("other.txt"), b"x").unwrap();
        std::fs::write(tmp.0.join("swap.vhdx"), b"not in a subfolder").unwrap();
        let v = swap_files(&tmp.0.to_string_lossy());
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0]["bytes"], 4096);
        assert_eq!(v[0]["in_use"], false);
        assert!(v[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("GUID-A\\swap.vhdx"));
        assert!(v[0]["modified_ms"].is_number());
        assert!(swap_files(&tmp.file("does-not-exist")).is_empty());
    }

    #[test]
    fn file_in_use_is_true_only_while_another_handle_blocks_sharing() {
        let tmp = Tmp::new("inuse");
        let p = write(&tmp, "swap.vhdx", b"data");
        assert!(!file_in_use(&p));
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&p)
            .unwrap();
        assert!(file_in_use(&p), "exclusive handle held");
        drop(held);
        assert!(!file_in_use(&p), "released");
        // A file that does not exist is not "in use".
        assert!(!file_in_use(&tmp.file("nope.vhdx")));
    }

    #[test]
    fn find_size_reads_the_entry_and_returns_none_for_missing_files() {
        let tmp = Tmp::new("find");
        let p = tmp.file("f.bin");
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all(&[1u8; 1234]).unwrap();
        drop(f);
        assert_eq!(find_size(&p).map(|x| x.0), Some(1234));
        assert!(find_size(&tmp.file("missing")).is_none());
    }

    #[test]
    fn list_files_with_ext_matches_the_extension_in_any_case() {
        let tmp = Tmp::new("ext");
        for n in ["a.vhdx", "b.VHDX", "c.txt", "vhdx"] {
            std::fs::write(tmp.file(n), b"x").unwrap();
        }
        let mut got = list_files_with_ext(&tmp.0.to_string_lossy(), "vhdx");
        got.sort();
        let names: Vec<_> = got
            .iter()
            .map(|p| {
                Path::new(p)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        assert_eq!(names, ["a.vhdx", "b.VHDX"]);
        assert!(list_files_with_ext(&tmp.file("missing"), "vhdx").is_empty());
    }
}
