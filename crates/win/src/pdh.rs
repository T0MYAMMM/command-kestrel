//! Performance counters (PDH) with English counter paths, so they work on any
//! Windows display language. Used for CPU utility (matches Task Manager),
//! per-core load, thermal zones and pagefile usage.

use windows_sys::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W,
    PDH_FMT_DOUBLE, PDH_MORE_DATA,
};

use crate::util::{from_wide_ptr, wide};

const PDH_FMT_NOCAP100: u32 = 0x8000;

/// One open PDH query with the counters this helper needs.
pub struct Pdh {
    query: isize,
    cpu_total: isize,
    cpu_cores: isize,
    thermal: isize,
    pagefile: isize,
    pub errors: Vec<String>,
}

impl Pdh {
    /// Open the query and add counters; a counter that fails is recorded, not fatal.
    pub fn open() -> Self {
        let mut query = 0isize;
        let mut errors = Vec::new();
        let st = unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut query) };
        if st != 0 {
            errors.push(format!("PdhOpenQuery 0x{st:08X}"));
        }
        let mut add = |path: &str| -> isize {
            if query == 0 {
                return 0;
            }
            let mut h = 0isize;
            let w = wide(path);
            let st = unsafe { PdhAddEnglishCounterW(query, w.as_ptr(), 0, &mut h) };
            if st != 0 {
                errors.push(format!("{path}: 0x{st:08X}"));
                0
            } else {
                h
            }
        };
        let cpu_total = add(r"\Processor Information(_Total)\% Processor Utility");
        let cpu_cores = add(r"\Processor Information(*)\% Processor Utility");
        let thermal = add(r"\Thermal Zone Information(*)\Temperature");
        let pagefile = add(r"\Paging File(_Total)\% Usage");
        let pdh = Self {
            query,
            cpu_total,
            cpu_cores,
            thermal,
            pagefile,
            errors,
        };
        pdh.collect();
        pdh
    }

    /// Sample all counters (rate counters need two samples).
    pub fn collect(&self) {
        if self.query != 0 {
            unsafe {
                PdhCollectQueryData(self.query);
            }
        }
    }

    /// Total CPU utility in percent.
    pub fn cpu_total(&self) -> Option<f64> {
        single(self.cpu_total).map(|v| v.clamp(0.0, 100.0))
    }

    /// Per logical processor utility, ordered by instance name.
    pub fn cpu_cores(&self) -> Vec<f64> {
        let mut items: Vec<(String, f64)> = array(self.cpu_cores)
            .into_iter()
            .filter(|(n, _)| !n.contains("_Total"))
            .collect();
        items.sort_by_key(|(n, _)| core_sort_key(n));
        items
            .into_iter()
            .map(|(_, v)| v.clamp(0.0, 100.0))
            .collect()
    }

    /// Thermal zone temperatures in Celsius (counter reports Kelvin).
    pub fn temps_c(&self) -> Vec<(String, f64)> {
        array(self.thermal)
            .into_iter()
            .filter(|(_, k)| *k > 200.0)
            .map(|(n, k)| (n, ((k - 273.15) * 10.0).round() / 10.0))
            .collect()
    }

    /// Pagefile usage in percent of its current size.
    pub fn pagefile_pct(&self) -> Option<f64> {
        single(self.pagefile)
    }
}

fn core_sort_key(name: &str) -> (u32, u32) {
    let mut it = name
        .split(',')
        .map(|p| p.trim().parse::<u32>().unwrap_or(u32::MAX));
    (it.next().unwrap_or(0), it.next().unwrap_or(0))
}

fn single(counter: isize) -> Option<f64> {
    if counter == 0 {
        return None;
    }
    let mut v: PDH_FMT_COUNTERVALUE = unsafe { std::mem::zeroed() };
    let st = unsafe {
        PdhGetFormattedCounterValue(
            counter,
            PDH_FMT_DOUBLE | PDH_FMT_NOCAP100,
            std::ptr::null_mut(),
            &mut v,
        )
    };
    if st != 0 || v.CStatus > 1 {
        return None;
    }
    Some(unsafe { v.Anonymous.doubleValue })
}

fn array(counter: isize) -> Vec<(String, f64)> {
    if counter == 0 {
        return Vec::new();
    }
    let fmt = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;
    let mut size: u32 = 0;
    let mut count: u32 = 0;
    let st = unsafe {
        PdhGetFormattedCounterArrayW(counter, fmt, &mut size, &mut count, std::ptr::null_mut())
    };
    if st != PDH_MORE_DATA || size == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u64; (size as usize).div_ceil(8) + 1];
    let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
    let st = unsafe { PdhGetFormattedCounterArrayW(counter, fmt, &mut size, &mut count, items) };
    if st != 0 {
        return Vec::new();
    }
    (0..count as usize)
        .filter_map(|i| {
            let item = unsafe { &*items.add(i) };
            if item.FmtValue.CStatus > 1 {
                return None;
            }
            let name = unsafe { from_wide_ptr(item.szName) };
            Some((name, unsafe { item.FmtValue.Anonymous.doubleValue }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_instances_sort_by_group_then_number_not_as_text() {
        // PDH names processor instances "group,core".
        let mut names = vec!["0,10", "0,2", "1,0", "0,1", "0,0"];
        names.sort_by_key(|n| core_sort_key(n));
        assert_eq!(names, ["0,0", "0,1", "0,2", "0,10", "1,0"]);
    }

    #[test]
    fn core_sort_key_reads_group_and_core() {
        assert_eq!(core_sort_key("0,3"), (0, 3));
        assert_eq!(core_sort_key("2, 7"), (2, 7));
        assert_eq!(core_sort_key("5"), (5, 0));
        assert_eq!(core_sort_key(""), (u32::MAX, 0));
    }

    #[test]
    fn the_total_instance_sorts_after_every_numbered_core() {
        assert!(core_sort_key("_Total") > core_sort_key("63,63"));
        assert!(core_sort_key("0,_Total") > core_sort_key("0,63"));
    }
}
