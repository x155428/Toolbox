//! 提醒计划推算：由频率配置计算下一次触发时间。
//!
//! - `times`：提醒多次（次数 + 间隔），次数达到上限后结束；
//! - `weekly`：按周几位掩码周期重复，每次都落在相同的本地时分。
//!
//! 时间换算统一走 Win32 的 SYSTEMTIME（本机本地时区），不引入额外时间库。

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    TzSpecificLocalTimeToSystemTime,
};

/// unix 纪元与 FILETIME 纪元（1601-01-01）之间的秒数差。
const EPOCH_DIFF_SECS: i64 = 11_644_473_600;

/// 本地日期时间。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LocalDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 周几（0=周日 … 6=周六）。
    pub weekday: u32,
}

/// unix 秒 → 本地日期时间。
pub(crate) fn local_from_unix(ts: i64) -> Option<LocalDateTime> {
    let ticks = (ts + EPOCH_DIFF_SECS).checked_mul(10_000_000)?;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    unsafe { FileTimeToSystemTime(&ft, &mut utc).ok()? };
    let mut local = SYSTEMTIME::default();
    unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()? };
    Some(LocalDateTime {
        year: local.wYear as i32,
        month: local.wMonth as u32,
        day: local.wDay as u32,
        hour: local.wHour as u32,
        minute: local.wMinute as u32,
        second: local.wSecond as u32,
        weekday: local.wDayOfWeek as u32,
    })
}

/// 本地日期时间 → unix 秒。
pub(crate) fn unix_from_local(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> Option<i64> {
    let local = SYSTEMTIME {
        wYear: year as u16,
        wMonth: month as u16,
        wDayOfWeek: 0,
        wDay: day as u16,
        wHour: hour as u16,
        wMinute: minute as u16,
        wSecond: second as u16,
        wMilliseconds: 0,
    };
    let mut utc = SYSTEMTIME::default();
    unsafe { TzSpecificLocalTimeToSystemTime(None, &local, &mut utc).ok()? };
    let mut ft = FILETIME::default();
    unsafe { SystemTimeToFileTime(&utc, &mut ft).ok()? };
    let ticks = (((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64) as i64;
    Some(ticks / 10_000_000 - EPOCH_DIFF_SECS)
}

/// 计算下一次触发时间；`None` 表示提醒计划结束。
///
/// `prev_fire` 为本次已触发的计划时间，`fired` 为本次触发后的累计次数。
pub(crate) fn next_fire(
    repeat_kind: &str,
    count: i64,
    interval_value: i64,
    interval_unit: &str,
    weekdays: i64,
    fired: i64,
    prev_fire: i64,
) -> Option<i64> {
    match repeat_kind {
        "weekly" => next_weekly(weekdays, prev_fire),
        _ => {
            if count > 0 && fired >= count {
                return None;
            }
            let step = interval_seconds(interval_value, interval_unit);
            let mut next = prev_fire + step;
            // 休眠 / 关机期间错过多个周期时，直接跳到当前时间之后，避免连环补发。
            let now = now_secs();
            if next <= now {
                let missed = (now - prev_fire).max(0) / step + 1;
                next = prev_fire + missed * step;
            }
            if next <= prev_fire {
                next = prev_fire + step;
            }
            Some(next)
        }
    }
}

fn interval_seconds(value: i64, unit: &str) -> i64 {
    let value = value.max(1);
    if unit == "hour" {
        value * 3600
    } else {
        value * 60
    }
}

/// 在周几位掩码中找下一个匹配的日期，保持相同的本地时分。
fn next_weekly(weekdays: i64, prev_fire: i64) -> Option<i64> {
    let mask = weekdays & 0x7f;
    if mask == 0 {
        return None;
    }
    let now = now_secs();
    let base_ts = prev_fire.max(now);
    let base = local_from_unix(base_ts)?;
    let base_days = days_from_civil(base.year, base.month, base.day);
    // 最多向后找 8 天，必然覆盖完整一周。
    for offset in 1..=8i64 {
        let days = base_days + offset;
        let weekday_mon = ((days + 3).rem_euclid(7)) as u32; // 1970-01-01 为周四
        if mask & (1i64 << weekday_mon) == 0 {
            continue;
        }
        let (year, month, day) = civil_from_days(days);
        let ts = unix_from_local(year, month, day, base.hour, base.minute, base.second)?;
        if ts > prev_fire && ts > now {
            return Some(ts);
        }
    }
    None
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

/// 公历日期 → 距 1970-01-01 的天数（Howard Hinnant 算法）。
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month as i64;
    let d = day as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 距 1970-01-01 的天数 → 公历日期。
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year as i32, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip() {
        for (y, m, d) in [(1970, 1, 1), (2024, 2, 29), (2026, 11, 26), (1999, 12, 31)] {
            let days = days_from_civil(y, m, d);
            assert_eq!(civil_from_days(days), (y, m, d));
        }
    }

    #[test]
    fn times_stops_at_count() {
        let prev = 1_800_000_000;
        assert_eq!(next_fire("times", 3, 0, "minute", 0, 3, prev), None);
        let next = next_fire("times", 3, 2, "minute", 0, 1, prev).unwrap();
        assert_eq!(next, prev + 120);
    }

    #[test]
    fn weekly_without_weekdays_ends() {
        assert_eq!(next_fire("weekly", 0, 0, "minute", 0, 0, 1_800_000_000), None);
    }
}
