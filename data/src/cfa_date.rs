//! Swift `Date` (`CFAbsoluteTime` — seconds since `2001-01-01T00:00:00Z`) and uppercase `UUID`
//! serialization compatibility, plus local-timezone date formatting portable across native and Wasm.

use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, Timelike, Utc};
#[cfg(not(target_arch = "wasm32"))]
use chrono::{Offset, TimeZone};
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use uuid::Uuid;

/// Seconds between Unix epoch (`1970-01-01T00:00:00Z`) and Core Foundation reference date (`2001-01-01T00:00:00Z`).
pub const CF_EPOCH_OFFSET: f64 = 978_307_200.0;

/// Date encoded as floating-point seconds since `2001-01-01T00:00:00Z`, matching Swift `JSONEncoder` `.deferredToDate`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CfDate(pub f64);

impl Eq for CfDate {}

impl PartialOrd for CfDate {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CfDate {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl CfDate {
    pub const DISTANT_PAST: Self = Self(-63_114_076_800.0);

    pub fn from_cf_secs(cf_secs: f64) -> Self {
        Self(cf_secs)
    }

    pub fn cf_secs(self) -> f64 {
        self.0
    }

    pub fn from_unix_secs(unix_secs: f64) -> Self {
        Self(unix_secs - CF_EPOCH_OFFSET)
    }

    pub fn to_unix_secs(self) -> f64 {
        self.0 + CF_EPOCH_OFFSET
    }

    pub fn from_unix_ms(unix_ms: f64) -> Self {
        Self::from_unix_secs(unix_ms / 1000.0)
    }

    pub fn to_unix_ms(self) -> f64 {
        self.to_unix_secs() * 1000.0
    }

    pub fn add_secs(self, delta_secs: f64) -> Self {
        Self(self.0 + delta_secs)
    }

    pub fn secs_since(self, earlier: Self) -> f64 {
        self.0 - earlier.0
    }

    pub fn now() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let secs = Utc::now().timestamp_millis() as f64 / 1000.0;
            Self::from_unix_secs(secs)
        }
        #[cfg(target_arch = "wasm32")]
        {
            // Fallback when no host timestamp is supplied; live UI paths always pass `now_ms`.
            Self::from_unix_secs(1_765_400_000.0)
        }
    }

    pub fn to_local_datetime(self) -> DateTime<FixedOffset> {
        let millis = (self.to_unix_secs() * 1000.0).round() as i64;
        local_datetime_from_millis(millis)
    }

    pub fn to_utc_datetime(self) -> DateTime<Utc> {
        let millis = (self.to_unix_secs() * 1000.0).round() as i64;
        DateTime::<Utc>::from_timestamp_millis(millis)
            .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).unwrap())
    }

    /// Local ISO-8601 timestamp with timezone offset (`2026-03-14T09:30:00-07:00` or `Z`), matching Swift `Output.date`.
    pub fn format_iso8601_local(self) -> String {
        let dt = self.to_local_datetime();
        if dt.offset().local_minus_utc() == 0 {
            dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()
        } else {
            dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string()
        }
    }

    /// UTC ISO-8601 timestamp (`2026-03-14T16:30:00Z`), matching Swift `Date.formatted(.iso8601)`.
    pub fn format_iso8601_utc(self) -> String {
        self.to_utc_datetime()
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string()
    }

    /// ISO calendar day (`2026-11-07`) in local time, for export file names.
    pub fn format_iso_day(self) -> String {
        self.to_local_datetime().format("%Y-%m-%d").to_string()
    }

    pub fn is_same_local_day(self, other: Self) -> bool {
        let a = self.to_local_datetime();
        let b = other.to_local_datetime();
        a.year() == b.year() && a.month() == b.month() && a.day() == b.day()
    }

    pub fn local_hour(self) -> u32 {
        self.to_local_datetime().hour()
    }

    /// `"Thursday, December 10"`
    pub fn format_today_label(self) -> String {
        let dt = self.to_local_datetime();
        format!(
            "{}, {} {}",
            weekday_wide(dt.weekday()),
            month_wide(dt.month()),
            dt.day()
        )
    }

    /// `"Dec 10"`
    pub fn format_month_day_short(self) -> String {
        let dt = self.to_local_datetime();
        format!("{} {}", month_short(dt.month()), dt.day())
    }

    /// `"9:30 AM"`
    pub fn format_hour_minute(self) -> String {
        let dt = self.to_local_datetime();
        let (is_pm, h12) = dt.hour12();
        format!(
            "{}:{:02} {}",
            h12,
            dt.minute(),
            if is_pm { "PM" } else { "AM" }
        )
    }

    /// `"Dec 10, 9:30 AM"`
    pub fn format_month_day_time(self) -> String {
        format!(
            "{}, {}",
            self.format_month_day_short(),
            self.format_hour_minute()
        )
    }

    /// `"9:30 AM"` if today, else `"Thu, 9:30 AM"` (or `"Dec 10, 9:30 AM"` if >6 days ago).
    pub fn format_meeting_list_time(self, now: Self) -> String {
        if self.is_same_local_day(now) {
            return self.format_hour_minute();
        }
        let diff_days = (now.0 - self.0) / 86_400.0;
        let dt = self.to_local_datetime();
        if (0.0..6.5).contains(&diff_days) {
            format!(
                "{} {}",
                weekday_short(dt.weekday()),
                self.format_hour_minute()
            )
        } else {
            self.format_month_day_time()
        }
    }

    /// `"Dec 10, 9:30 AM–10:15 AM"`
    pub fn format_when_range(self, ended: Option<Self>) -> String {
        let start = self.format_month_day_time();
        match ended {
            Some(end) => format!("{}–{}", start, end.format_hour_minute()),
            None => start,
        }
    }

    /// Named relative timestamp (`"just now"`, `"5 min ago"`, `"2 hr ago"`, `"yesterday"`, `"3 days ago"`).
    pub fn format_relative(self, now: Self) -> String {
        let secs = (now.0 - self.0).max(0.0);
        if secs < 45.0 {
            "just now".to_string()
        } else if secs < 3600.0 {
            let mins = (secs / 60.0).round().max(1.0) as i64;
            format!("{mins} min ago")
        } else if secs < 86_400.0 && self.is_same_local_day(now) {
            let hrs = (secs / 3600.0).round().max(1.0) as i64;
            format!("{hrs} hr ago")
        } else {
            let a_date = self.to_local_datetime().date_naive();
            let b_date = now.to_local_datetime().date_naive();
            let days = (b_date - a_date).num_days();
            if days == 1 {
                "yesterday".to_string()
            } else if (2..14).contains(&days) {
                format!("{days} days ago")
            } else {
                self.format_month_day_short()
            }
        }
    }
}

impl Serialize for CfDate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Emit integer JSON when exact integer to stay compact, else f64 — Swift JSONDecoder accepts both.
        if self.0.fract() == 0.0 && self.0.abs() < (i64::MAX as f64) {
            serializer.serialize_i64(self.0 as i64)
        } else {
            serializer.serialize_f64(self.0)
        }
    }
}

impl<'de> Deserialize<'de> for CfDate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CfDateVisitor;
        impl<'de> de::Visitor<'de> for CfDateVisitor {
            type Value = CfDate;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a CFAbsoluteTime number or ISO-8601 string")
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                Ok(CfDate(v))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(CfDate(v as f64))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(CfDate(v as f64))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                DateTime::parse_from_rfc3339(v)
                    .map(|dt| CfDate::from_unix_secs(dt.timestamp_millis() as f64 / 1000.0))
                    .map_err(|_| E::custom("invalid date string"))
            }
        }
        deserializer.deserialize_any(CfDateVisitor)
    }
}

/// Parses `after` / `before` tool filter dates matching `NotesLibrary.date(_:name:endOfDay:)`.
pub fn parse_filter_date(text: &str, name: &str, end_of_day: bool) -> Result<CfDate, String> {
    let trimmed = text.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Ok(CfDate::from_unix_secs(
            dt.timestamp_millis() as f64 / 1000.0,
        ));
    }
    if trimmed.len() == 10 {
        let parts: Vec<&str> = trimmed.split('-').collect();
        if parts.len() == 3 {
            if let (Ok(y), Ok(m), Ok(d)) = (
                parts[0].parse::<i32>(),
                parts[1].parse::<u32>(),
                parts[2].parse::<u32>(),
            ) {
                if let Some(day) = NaiveDate::from_ymd_opt(y, m, d) {
                    let target_day = if end_of_day {
                        day.checked_add_signed(Duration::days(1)).unwrap_or(day)
                    } else {
                        day
                    };
                    if let Some(naive_dt) = target_day.and_hms_opt(0, 0, 0) {
                        let local_dt = local_from_naive(naive_dt);
                        return Ok(CfDate::from_unix_secs(
                            local_dt.timestamp_millis() as f64 / 1000.0,
                        ));
                    }
                }
            }
        }
    }
    Err(format!(
        "`{name}` must be a date like 2026-03-14 or 2026-03-14T09:30:00-07:00, not '{trimmed}'."
    ))
}

/// Uppercase hyphenated UUID (`F7982D60-2011-4EB4-B8F4-79B5077B4385`) matching Swift `UUID.uuidString`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UpperUuid(pub Uuid);

impl Default for UpperUuid {
    fn default() -> Self {
        Self::new_v4()
    }
}

impl UpperUuid {
    pub fn new_v4() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self(Uuid::new_v4())
        }
        #[cfg(target_arch = "wasm32")]
        {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let n = NEXT.fetch_add(1, Ordering::Relaxed) as u128;
            let raw = (0xEA25_4070_0000_4000_8000_0000_0000_0000u128) | (n & 0x0000_FFFF_FFFF_FFFF);
            Self(Uuid::from_u128(raw))
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Uuid::parse_str(s.trim()).ok().map(Self)
    }

    pub fn as_upper_string(&self) -> String {
        let mut buf = [0u8; 36];
        self.0.as_hyphenated().encode_upper(&mut buf).to_string()
    }
}

impl fmt::Display for UpperUuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_upper_string())
    }
}

impl Serialize for UpperUuid {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.as_upper_string())
    }
}

impl<'de> Deserialize<'de> for UpperUuid {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Uuid::parse_str(&s)
            .map(UpperUuid)
            .map_err(|e| de::Error::custom(format!("invalid UUID '{s}': {e}")))
    }
}

pub fn local_datetime_from_millis(millis: i64) -> DateTime<FixedOffset> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let chrono::LocalResult::Single(dt) | chrono::LocalResult::Ambiguous(dt, _) =
            chrono::Local.timestamp_millis_opt(millis)
        {
            return dt.with_timezone(&dt.offset().fix());
        }
    }
    let utc = DateTime::<Utc>::from_timestamp_millis(millis)
        .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).unwrap());
    utc.with_timezone(&FixedOffset::east_opt(0).unwrap())
}

pub fn local_from_naive(naive: chrono::NaiveDateTime) -> DateTime<FixedOffset> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let chrono::LocalResult::Single(dt) | chrono::LocalResult::Ambiguous(dt, _) =
            chrono::Local.from_local_datetime(&naive)
        {
            return dt.with_timezone(&dt.offset().fix());
        }
    }
    DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc)
        .with_timezone(&FixedOffset::east_opt(0).unwrap())
}

fn weekday_wide(w: chrono::Weekday) -> &'static str {
    match w {
        chrono::Weekday::Mon => "Monday",
        chrono::Weekday::Tue => "Tuesday",
        chrono::Weekday::Wed => "Wednesday",
        chrono::Weekday::Thu => "Thursday",
        chrono::Weekday::Fri => "Friday",
        chrono::Weekday::Sat => "Saturday",
        chrono::Weekday::Sun => "Sunday",
    }
}

fn weekday_short(w: chrono::Weekday) -> &'static str {
    match w {
        chrono::Weekday::Mon => "Mon",
        chrono::Weekday::Tue => "Tue",
        chrono::Weekday::Wed => "Wed",
        chrono::Weekday::Thu => "Thu",
        chrono::Weekday::Fri => "Fri",
        chrono::Weekday::Sat => "Sat",
        chrono::Weekday::Sun => "Sun",
    }
}

fn month_wide(m: u32) -> &'static str {
    match m {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

fn month_short(m: u32) -> &'static str {
    match m {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    }
}
