//! Launch an approved PowerShell script elevated (UAC prompt). The helper never
//! decides what to run: the daemon writes the script after the user approves,
//! and Windows asks the user again through UAC.

use serde_json::{json, Value};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::util::{last_error, wide};

/// Start `powershell.exe -File <script>`; `elevated` asks for admin via UAC.
pub fn run_script(script: &str, elevated: bool) -> Value {
    if !script.to_lowercase().ends_with(".ps1") {
        return json!({"launched": false, "error": "only .ps1 scripts are allowed"});
    }
    let verb = wide(if elevated { "runas" } else { "open" });
    let file = wide("powershell.exe");
    let params = wide(&format!(
        "-NoProfile -ExecutionPolicy Bypass -File \"{script}\""
    ));
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if rc > 32 {
        json!({"launched": true})
    } else {
        let err = last_error();
        json!({"launched": false, "cancelled": err == 1223, "error_code": err})
    }
}
