use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

/// Human-readable size in binary units (`KB`, `MB`, ...), matching `src/utils/format.ts`.
pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    let mut val = bytes as f64 / 1024.0;
    let mut idx = 0;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if val >= 100.0 {
        format!("{val:.0} {}", UNITS[idx])
    } else {
        format!("{val:.1} {}", UNITS[idx])
    }
}

fn local_offset() -> UtcOffset {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[allow(non_snake_case)]
        struct SystemTime {
            wYear: u16,
            wMonth: u16,
            wDayOfWeek: u16,
            wDay: u16,
            wHour: u16,
            wMinute: u16,
            wSecond: u16,
            wMilliseconds: u16,
        }
        #[repr(C)]
        #[allow(non_snake_case)]
        struct TimeZoneInformation {
            Bias: i32,
            StandardName: [u16; 32],
            StandardDate: SystemTime,
            StandardBias: i32,
            DaylightName: [u16; 32],
            DaylightDate: SystemTime,
            DaylightBias: i32,
        }
        extern "system" {
            fn GetTimeZoneInformation(lpTimeZoneInformation: *mut TimeZoneInformation) -> u32;
        }
        let mut tzi = unsafe { std::mem::zeroed::<TimeZoneInformation>() };
        let res = unsafe { GetTimeZoneInformation(&mut tzi) };
        if res != u32::MAX {
            let bias_minutes = tzi.Bias + if res == 2 { tzi.DaylightBias } else { tzi.StandardBias };
            if let Ok(offset) = UtcOffset::from_whole_seconds(-bias_minutes * 60) {
                return offset;
            }
        }
    }
    UtcOffset::UTC
}

/// Formats an RFC-3339 timestamp for the sidebar chat list (`HH:MM` today, `M/D` earlier).
pub fn format_chat_time(iso: &str) -> String {
    let Ok(dt) = OffsetDateTime::parse(iso.trim(), &Rfc3339) else {
        return String::new();
    };
    let offset = local_offset();
    let local = dt.to_offset(offset);
    let now = OffsetDateTime::now_utc().to_offset(offset);
    if local.date() == now.date() {
        format!("{:02}:{:02}", local.hour(), local.minute())
    } else {
        format!("{}/{}", u8::from(local.month()), local.day())
    }
}

/// Formats a Unix epoch timestamp (seconds) as `YYYY-MM-DD HH:MM`.
pub fn format_unix_timestamp(ts: Option<u64>) -> String {
    let Some(secs) = ts else {
        return "—".to_string();
    };
    let Ok(secs_i64) = i64::try_from(secs) else {
        return "—".to_string();
    };
    let Ok(dt) = OffsetDateTime::from_unix_timestamp(secs_i64) else {
        return "—".to_string();
    };
    let local = dt.to_offset(local_offset());
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        local.year(),
        u8::from(local.month()),
        local.day(),
        local.hour(),
        local.minute()
    )
}

/// Formats an RFC-3339 timestamp for backup previews (`YYYY-MM-DD HH:MM`).
pub fn format_iso_datetime(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return "—".to_string();
    }
    let Ok(dt) = OffsetDateTime::parse(trimmed, &Rfc3339) else {
        return trimmed.to_string();
    };
    let local = dt.to_offset(local_offset());
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        local.year(),
        u8::from(local.month()),
        local.day(),
        local.hour(),
        local.minute()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_byte_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(105 * 1024), "105 KB");
    }
}
