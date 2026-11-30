//! Physical disk health: model and bus (no admin), temperature and the NVMe
//! SMART/health log when the driver allows it. Anything refused is reported
//! as `needs_admin` instead of failing.

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Ioctl::{
    NVMeDataTypeLogPage, PropertyStandardQuery, ProtocolTypeNvme, StorageDeviceProperty,
    StorageDeviceProtocolSpecificProperty, StorageDeviceTemperatureProperty,
    IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROTOCOL_SPECIFIC_DATA,
    STORAGE_TEMPERATURE_DATA_DESCRIPTOR,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

use crate::util::{last_error, wide, Handle};

const NVME_LOG_PAGE_HEALTH_INFO: u32 = 2;

/// Health facts for PhysicalDrive0..7.
pub fn snapshot() -> Value {
    let mut disks = Vec::new();
    for n in 0..8 {
        let path = format!(r"\\.\PhysicalDrive{n}");
        let w = wide(&path);
        let h = unsafe {
            CreateFileW(
                w.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        let Some(h) = Handle::new(h) else { continue };
        disks.push(json!({
            "index": n,
            "device": device_info(&h),
            "temperature": temperature(&h),
            "nvme_health": nvme_health(&h),
        }));
    }
    json!({"disks": disks})
}

fn ioctl(h: &Handle, input: &[u8], out: &mut [u8]) -> Result<u32, u32> {
    let mut ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            h.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            input.as_ptr().cast(),
            input.len() as u32,
            out.as_mut_ptr().cast(),
            out.len() as u32,
            &mut ret,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(last_error())
    } else {
        Ok(ret)
    }
}

fn query_bytes(property: i32, extra: &[u8]) -> Vec<u8> {
    let mut q = Vec::with_capacity(8 + extra.len().max(4));
    q.extend_from_slice(&property.to_le_bytes());
    q.extend_from_slice(&PropertyStandardQuery.to_le_bytes());
    if extra.is_empty() {
        q.extend_from_slice(&[0u8; 4]);
    } else {
        q.extend_from_slice(extra);
    }
    q
}

fn err_json(code: u32) -> Value {
    json!({"available": false, "needs_admin": code == ERROR_ACCESS_DENIED, "error_code": code})
}

fn device_info(h: &Handle) -> Value {
    let mut out = vec![0u8; 1024];
    match ioctl(h, &query_bytes(StorageDeviceProperty, &[]), &mut out) {
        Err(code) => err_json(code),
        Ok(_) => {
            let d = unsafe { &*(out.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR) };
            let s = |off: u32| -> Option<String> {
                if off == 0 || off as usize >= out.len() {
                    return None;
                }
                let bytes = &out[off as usize..];
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                Some(String::from_utf8_lossy(&bytes[..end]).trim().to_string())
            };
            let bus = match d.BusType {
                7 => "USB",
                11 => "SATA",
                17 => "NVMe",
                10 => "SAS",
                3 => "ATA",
                _ => "other",
            };
            json!({"available": true, "model": s(d.ProductIdOffset), "vendor": s(d.VendorIdOffset), "firmware": s(d.ProductRevisionOffset), "bus": bus})
        }
    }
}

fn temperature(h: &Handle) -> Value {
    let mut out = vec![0u8; 512];
    match ioctl(
        h,
        &query_bytes(StorageDeviceTemperatureProperty, &[]),
        &mut out,
    ) {
        Err(code) => err_json(code),
        Ok(_) => {
            let d = unsafe { &*(out.as_ptr() as *const STORAGE_TEMPERATURE_DATA_DESCRIPTOR) };
            let t = d.TemperatureInfo[0].Temperature;
            json!({"available": true, "celsius": t, "warning_c": d.WarningTemperature, "critical_c": d.CriticalTemperature})
        }
    }
}

fn nvme_health(h: &Handle) -> Value {
    let psd_len = std::mem::size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
    let psd = STORAGE_PROTOCOL_SPECIFIC_DATA {
        ProtocolType: ProtocolTypeNvme,
        DataType: NVMeDataTypeLogPage as u32,
        ProtocolDataRequestValue: NVME_LOG_PAGE_HEALTH_INFO,
        ProtocolDataRequestSubValue: 0,
        ProtocolDataOffset: psd_len as u32,
        ProtocolDataLength: 512,
        FixedProtocolReturnData: 0,
        ProtocolDataRequestSubValue2: 0,
        ProtocolDataRequestSubValue3: 0,
        ProtocolDataRequestSubValue4: 0,
    };
    let psd_bytes = unsafe {
        std::slice::from_raw_parts(
            (&psd as *const STORAGE_PROTOCOL_SPECIFIC_DATA).cast::<u8>(),
            psd_len,
        )
    };
    let mut extra = psd_bytes.to_vec();
    extra.extend_from_slice(&[0u8; 512]);
    let input = query_bytes(StorageDeviceProtocolSpecificProperty, &extra);
    let mut out = vec![0u8; input.len()];
    match ioctl(h, &input, &mut out) {
        Err(code) => err_json(code),
        Ok(_) => {
            // STORAGE_PROTOCOL_DATA_DESCRIPTOR = Version, Size, then the PSD echo.
            let echo = unsafe { &*(out.as_ptr().add(8) as *const STORAGE_PROTOCOL_SPECIFIC_DATA) };
            let start = 8 + echo.ProtocolDataOffset as usize;
            if echo.ProtocolDataLength < 512 || start + 512 > out.len() {
                return json!({"available": false, "error": "short NVMe log"});
            }
            let log = &out[start..start + 512];
            let u128_low = |off: usize| u64::from_le_bytes(log[off..off + 8].try_into().unwrap());
            let kelvin = u16::from_le_bytes([log[1], log[2]]) as i32;
            json!({
                "available": true,
                "critical_warning": log[0],
                "temperature_c": (kelvin > 0).then_some(kelvin - 273),
                "available_spare_pct": log[3],
                "spare_threshold_pct": log[4],
                "percentage_used": log[5],
                "data_read_bytes": u128_low(32).saturating_mul(512_000),
                "data_written_bytes": u128_low(48).saturating_mul(512_000),
                "power_cycles": u128_low(112),
                "power_on_hours": u128_low(128),
                "unsafe_shutdowns": u128_low(144),
                "media_errors": u128_low(160),
                "error_log_entries": u128_low(176),
            })
        }
    }
}
