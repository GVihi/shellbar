//! System numbers shown in the bar: CPU load, memory load, battery.

use std::mem::size_of;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

/// All values are percentages, 0..=100.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub cpu: f32,
    pub ram: f32,
    /// `None` on machines without a battery (desktops, most VMs).
    pub battery: Option<Battery>,
}

/// CPU load needs two samples, so the sampler remembers the previous one.
pub struct Sampler {
    last: Option<(u64, u64, u64)>,
}

fn filetime(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

impl Sampler {
    pub fn new() -> Self {
        Sampler { last: None }
    }

    pub fn sample(&mut self) -> Stats {
        Stats {
            cpu: self.cpu(),
            ram: ram(),
            battery: battery(),
        }
    }

    fn cpu(&mut self) -> f32 {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ok = unsafe {
            GetSystemTimes(
                Some(&mut idle as *mut FILETIME),
                Some(&mut kernel as *mut FILETIME),
                Some(&mut user as *mut FILETIME),
            )
        };
        if ok.is_err() {
            return 0.0;
        }

        // `kernel` already includes idle time.
        let now = (filetime(idle), filetime(kernel), filetime(user));
        let load = match self.last {
            Some((idle0, kernel0, user0)) => {
                let total = now.1.wrapping_sub(kernel0) + now.2.wrapping_sub(user0);
                let busy = total.saturating_sub(now.0.wrapping_sub(idle0));
                if total == 0 {
                    0.0
                } else {
                    100.0 * busy as f32 / total as f32
                }
            }
            None => 0.0,
        };
        self.last = Some(now);
        load.clamp(0.0, 100.0)
    }
}

fn ram() -> f32 {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    match unsafe { GlobalMemoryStatusEx(&mut status) } {
        Ok(()) => status.dwMemoryLoad as f32,
        Err(_) => 0.0,
    }
}

fn battery() -> Option<Battery> {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status).ok()? };
    // BatteryFlag bit 7 (128) = no system battery; 255 percent = unknown.
    if status.BatteryFlag & 128 != 0 || status.BatteryLifePercent > 100 {
        return None;
    }
    Some(Battery {
        percent: status.BatteryLifePercent,
        charging: status.ACLineStatus == 1,
    })
}
