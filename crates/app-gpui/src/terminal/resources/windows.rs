//! Native counters avoid starting a hidden PowerShell process every three seconds.
use super::{Disk, Instant, Probe, Reading, Sample};
use std::{ffi::c_void, os::windows::ffi::OsStrExt, ptr};
use windows_sys::Win32::{
    Foundation::FILETIME,
    NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK},
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::{
        ProcessStatus::{ENUM_PAGE_FILE_INFORMATION, EnumPageFilesW},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::GetSystemTimes,
    },
};

fn disk() -> Option<Disk> {
    let path: Vec<_> = std::env::var_os("SystemRoot")?
        .encode_wide()
        .chain([0])
        .collect();
    let (mut available, mut total) = (0, 0);
    // The path is NUL terminated and the two outputs live for the call.
    let ok =
        unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut available, &mut total, ptr::null_mut()) };
    (ok != 0 && total > 0 && available <= total).then_some(Disk { total, available })
}

fn network() -> Option<(f64, f64)> {
    let mut table = ptr::null_mut();
    // GetIfTable2 owns a variable-size array of NumEntries rows until FreeMibTable.
    unsafe {
        if GetIfTable2(&mut table) != 0 {
            return None;
        }
        let rows = std::slice::from_raw_parts(
            ptr::addr_of!((*table).Table)
                .cast::<windows_sys::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        );
        let mut totals = (0., 0.);
        for row in rows
            .iter()
            .filter(|row| row.Type != IF_TYPE_SOFTWARE_LOOPBACK)
        {
            totals.0 += row.InOctets as f64;
            totals.1 += row.OutOctets as f64;
        }
        FreeMibTable(table.cast());
        Some(totals)
    }
}

fn pagefile_usage() -> Option<f64> {
    unsafe extern "system" fn count(
        context: *mut c_void,
        info: *mut ENUM_PAGE_FILE_INFORMATION,
        _: *const u16,
    ) -> i32 {
        // EnumPageFilesW calls us synchronously with our live accumulator.
        unsafe {
            let totals = &mut *context.cast::<(f64, f64)>();
            totals.0 += (*info).TotalInUse as f64;
            totals.1 += (*info).TotalSize as f64;
        }
        1
    }
    let mut totals = (0f64, 0f64);
    if unsafe { EnumPageFilesW(Some(count), ptr::addr_of_mut!(totals).cast()) } == 0 {
        return None;
    }
    Some(100. * totals.0 / totals.1.max(1.))
}

pub(super) fn sample(probe: Probe) -> Option<Reading> {
    if probe == Probe::Disk {
        return disk().map(Reading::Disk);
    }
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    // All outputs have the corresponding Win32 layout. Kernel time includes idle.
    unsafe {
        if GlobalMemoryStatusEx(&mut memory) == 0
            || GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0
        {
            return None;
        }
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    let total = ticks(kernel) + ticks(user);
    let (rx, tx) = network()?;
    Some(Reading::Full(Sample {
        at: Instant::now(),
        busy: total.saturating_sub(ticks(idle)) as f64,
        total: total as f64,
        ram: memory.dwMemoryLoad as f64,
        swap: pagefile_usage()?,
        rx,
        tx,
        disk: if probe == Probe::All { disk() } else { None },
    }))
}
