//! Small helpers for wide strings, handles and errors.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE};

/// Encode a Rust string as a NUL-terminated UTF-16 buffer.
pub fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Decode a UTF-16 buffer up to the first NUL.
pub fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Decode a NUL-terminated UTF-16 pointer.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated UTF-16 string.
pub unsafe fn from_wide_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// Last Win32 error code of this thread.
pub fn last_error() -> u32 {
    unsafe { GetLastError() }
}

/// Owned Win32 handle closed on drop.
pub struct Handle(pub HANDLE);

impl Handle {
    /// Wrap a handle; returns None for null or INVALID_HANDLE_VALUE.
    pub fn new(h: HANDLE) -> Option<Self> {
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(Self(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// Unix time in milliseconds.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Combine a high/low DWORD pair.
pub fn hilo(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | low as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_is_nul_terminated_and_round_trips_any_text() {
        for s in ["", "C:\\Temp", "Ünïcode 名前 😀", "path with spaces"] {
            let w = wide(s);
            assert_eq!(w.last(), Some(&0), "NUL terminator for {s:?}");
            assert_eq!(from_wide(&w), s);
        }
    }

    #[test]
    fn from_wide_stops_at_the_first_nul_and_accepts_a_buffer_without_one() {
        assert_eq!(from_wide(&[b'a' as u16, b'b' as u16, 0, b'c' as u16]), "ab");
        assert_eq!(from_wide(&[b'a' as u16, b'b' as u16]), "ab");
        assert_eq!(from_wide(&[]), "");
        assert_eq!(from_wide(&[0, 0]), "");
        // A lone surrogate becomes U+FFFD instead of failing.
        assert_eq!(from_wide(&[0xD800, 0]), "\u{FFFD}");
    }

    #[test]
    fn hilo_joins_the_two_dwords() {
        assert_eq!(hilo(0, 0), 0);
        assert_eq!(hilo(0, u32::MAX), u32::MAX as u64);
        assert_eq!(hilo(1, 0), 1 << 32);
        assert_eq!(hilo(u32::MAX, u32::MAX), u64::MAX);
        // A file of exactly 5 GiB, as FindFirstFile reports it.
        assert_eq!(hilo(1, 1 << 30), 5 * 1024 * 1024 * 1024);
    }
}
