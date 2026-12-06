//! Battery facts through the battery class driver (IOCTL_BATTERY_*), which
//! works without admin, plus GetSystemPowerStatus. Falls back to
//! `powercfg /batteryreport /xml` for the design capacity if the driver reports 0.

use serde_json::{json, Value};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, GUID_DEVCLASS_BATTERY,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Power::{
    BatteryDeviceName, BatteryEstimatedTime, BatteryInformation, BatteryTemperature,
    GetSystemPowerStatus, BATTERY_INFORMATION, BATTERY_QUERY_INFORMATION, BATTERY_STATUS,
    BATTERY_WAIT_STATUS, IOCTL_BATTERY_QUERY_INFORMATION, IOCTL_BATTERY_QUERY_STATUS,
    IOCTL_BATTERY_QUERY_TAG, SYSTEM_POWER_STATUS,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

use crate::util::{from_wide, Handle};

/// Battery snapshot; `present: false` when the machine has no battery.
pub fn snapshot() -> Value {
    let mut sps: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    let sps_ok = unsafe { GetSystemPowerStatus(&mut sps) } != 0;
    let batteries = enumerate();
    let present =
        !batteries.is_empty() || (sps_ok && sps.BatteryFlag != 128 && sps.BatteryFlag != 255);
    json!({
        "present": present,
        "ac_online": sps_ok.then_some(sps.ACLineStatus == 1),
        "percent": (sps_ok && sps.BatteryLifePercent != 255).then_some(sps.BatteryLifePercent),
        "life_time_s": (sps_ok && sps.BatteryLifeTime != u32::MAX).then_some(sps.BatteryLifeTime),
        "batteries": batteries,
        "source": "IOCTL_BATTERY_QUERY_INFORMATION/STATUS + GetSystemPowerStatus",
    })
}

fn enumerate() -> Vec<Value> {
    let mut out = Vec::new();
    let hdev = unsafe {
        SetupDiGetClassDevsW(
            &GUID_DEVCLASS_BATTERY,
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if hdev == -1 {
        return out;
    }
    for idx in 0..8u32 {
        let mut did: SP_DEVICE_INTERFACE_DATA = unsafe { std::mem::zeroed() };
        did.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
        if unsafe {
            SetupDiEnumDeviceInterfaces(
                hdev,
                std::ptr::null(),
                &GUID_DEVCLASS_BATTERY,
                idx,
                &mut did,
            )
        } == 0
        {
            break;
        }
        let mut needed = 0u32;
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                hdev,
                &did,
                std::ptr::null_mut(),
                0,
                &mut needed,
                std::ptr::null_mut(),
            );
        }
        if needed == 0 {
            continue;
        }
        let mut buf = vec![0u64; (needed as usize).div_ceil(8) + 1];
        let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        unsafe {
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        }
        if unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                hdev,
                &did,
                detail,
                needed,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            continue;
        }
        let path_ptr = unsafe { std::ptr::addr_of!((*detail).DevicePath) as *const u16 };
        if let Some(v) = query_battery(path_ptr) {
            out.push(v);
        }
    }
    unsafe {
        SetupDiDestroyDeviceInfoList(hdev);
    }
    out
}

fn query_battery(path: *const u16) -> Option<Value> {
    let h = unsafe {
        CreateFileW(
            path,
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    let h = Handle::new(h)?;
    let wait: u32 = 0;
    let mut tag: u32 = 0;
    let mut ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            h.0,
            IOCTL_BATTERY_QUERY_TAG,
            (&wait as *const u32).cast(),
            4,
            (&mut tag as *mut u32).cast(),
            4,
            &mut ret,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || tag == 0 {
        return None;
    }
    let query = |level: i32, out: *mut u8, len: u32| -> bool {
        let q = BATTERY_QUERY_INFORMATION {
            BatteryTag: tag,
            InformationLevel: level,
            AtRate: 0,
        };
        let mut ret = 0u32;
        unsafe {
            DeviceIoControl(
                h.0,
                IOCTL_BATTERY_QUERY_INFORMATION,
                (&q as *const BATTERY_QUERY_INFORMATION).cast(),
                std::mem::size_of::<BATTERY_QUERY_INFORMATION>() as u32,
                out.cast(),
                len,
                &mut ret,
                std::ptr::null_mut(),
            ) != 0
        }
    };
    let mut info: BATTERY_INFORMATION = unsafe { std::mem::zeroed() };
    let info_ok = query(
        BatteryInformation,
        (&mut info as *mut BATTERY_INFORMATION).cast(),
        std::mem::size_of::<BATTERY_INFORMATION>() as u32,
    );
    let mut est: u32 = 0;
    let est_ok = query(BatteryEstimatedTime, (&mut est as *mut u32).cast(), 4);
    let mut temp: u32 = 0;
    let temp_ok = query(BatteryTemperature, (&mut temp as *mut u32).cast(), 4);
    let mut name = [0u16; 128];
    let name_ok = query(BatteryDeviceName, name.as_mut_ptr().cast(), 256);

    let ws = BATTERY_WAIT_STATUS {
        BatteryTag: tag,
        Timeout: 0,
        PowerState: 0,
        LowCapacity: 0,
        HighCapacity: 0,
    };
    let mut st: BATTERY_STATUS = unsafe { std::mem::zeroed() };
    let st_ok = unsafe {
        DeviceIoControl(
            h.0,
            IOCTL_BATTERY_QUERY_STATUS,
            (&ws as *const BATTERY_WAIT_STATUS).cast(),
            std::mem::size_of::<BATTERY_WAIT_STATUS>() as u32,
            (&mut st as *mut BATTERY_STATUS).cast(),
            std::mem::size_of::<BATTERY_STATUS>() as u32,
            &mut ret,
            std::ptr::null_mut(),
        )
    } != 0;

    let mut design = info_ok.then_some(info.DesignedCapacity).filter(|v| *v > 0);
    let mut design_source = "IOCTL_BATTERY_QUERY_INFORMATION(BatteryInformation)";
    if design.is_none() {
        if let Some(d) = powercfg_design_capacity() {
            design = Some(d);
            design_source = "powercfg /batteryreport /xml";
        }
    }
    let unknown = 0x8000_0000u32;
    Some(json!({
        "name": name_ok.then(|| from_wide(&name)),
        "chemistry": info_ok.then(|| String::from_utf8_lossy(&info.Chemistry).trim_matches(char::from(0)).to_string()),
        "design_mwh": design,
        "design_source": design_source,
        "full_mwh": info_ok.then_some(info.FullChargedCapacity).filter(|v| *v > 0 && *v != unknown),
        "cycle_count": info_ok.then_some(info.CycleCount),
        "estimated_time_s": (est_ok && est != u32::MAX).then_some(est),
        "temperature_c": (temp_ok && temp > 0).then(|| (temp as f64 / 10.0 - 273.15).round()),
        "status": st_ok.then(|| json!({
            "online": st.PowerState & 1 != 0,
            "discharging": st.PowerState & 2 != 0,
            "charging": st.PowerState & 4 != 0,
            "critical": st.PowerState & 8 != 0,
            "capacity_mwh": (st.Capacity != u32::MAX).then_some(st.Capacity),
            "voltage_mv": (st.Voltage != u32::MAX).then_some(st.Voltage),
            "rate_mw": (st.Rate != i32::MIN && st.Rate as u32 != unknown).then_some(st.Rate),
        })),
    }))
}

/// Parse DesignCapacity from a powercfg battery report (only used as fallback).
fn powercfg_design_capacity() -> Option<u32> {
    let out = format!(r"{}\kestrel-batteryreport.xml", crate::storage::temp_dir());
    let status = std::process::Command::new("powercfg")
        .args(["/batteryreport", "/xml", "/output", &out])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?;
    if !status.success() {
        return None;
    }
    let raw = std::fs::read(&out).ok()?;
    let _ = std::fs::remove_file(&out);
    let text = decode_text(&raw);
    let start = text.find("<DesignCapacity>")? + "<DesignCapacity>".len();
    let end = text[start..].find('<')? + start;
    text[start..end].trim().parse().ok()
}

fn decode_text(raw: &[u8]) -> String {
    if raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xFE {
        let words: Vec<u16> = raw[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&words)
    } else {
        String::from_utf8_lossy(raw).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16le_with_bom(s: &str) -> Vec<u8> {
        let mut out = vec![0xFF, 0xFE];
        for u in s.encode_utf16() {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    #[test]
    fn powercfg_report_is_decoded_from_utf16le_with_bom() {
        let xml = "<DesignCapacity>  50000 </DesignCapacity>";
        assert_eq!(decode_text(&utf16le_with_bom(xml)), xml);
    }

    #[test]
    fn utf8_text_without_bom_is_decoded_as_is() {
        assert_eq!(decode_text(b"<a>1</a>"), "<a>1</a>");
        assert_eq!(decode_text("é".as_bytes()), "é");
    }

    #[test]
    fn empty_and_tiny_input_do_not_panic() {
        assert_eq!(decode_text(&[]), "");
        assert_eq!(decode_text(&[0xFF]), "\u{FFFD}");
        // BOM only.
        assert_eq!(decode_text(&[0xFF, 0xFE]), "");
        // Odd trailing byte after the BOM is ignored.
        assert_eq!(decode_text(&[0xFF, 0xFE, b'a', 0, b'b']), "a");
    }
}
