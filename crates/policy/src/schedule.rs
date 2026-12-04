//! Availability schedules and owner reservations.
//!
//! A window `{days: [mon], start: "22:00", end: "07:00"}` begins on each listed
//! day at `start` and ends at `end`, crossing midnight when `end <= start`
//! (`start == end` means 24 hours). Adjacent windows merge, so a lease may span
//! them. A lease is allowed only if its whole interval fits inside the merged
//! allowed windows, and only if it does not overlap any reserved window.

use compute_toll_core::clock::{Timestamp, add};
use jiff::civil::{Date, DateTime, Time, Weekday};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    #[serde(default)]
    pub timezone: ScheduleTimezone,
    /// If empty, any time is allowed (subject to `reserved`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed: Vec<Window>,
    /// Times the owner keeps for themselves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reserved: Vec<Window>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleTimezone {
    /// The owner machine's system time zone (daylight saving aware).
    #[default]
    Local,
    Utc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Day {
    pub const ALL: [Day; 7] = [
        Day::Mon,
        Day::Tue,
        Day::Wed,
        Day::Thu,
        Day::Fri,
        Day::Sat,
        Day::Sun,
    ];
    fn weekday(self) -> Weekday {
        match self {
            Day::Mon => Weekday::Monday,
            Day::Tue => Weekday::Tuesday,
            Day::Wed => Weekday::Wednesday,
            Day::Thu => Weekday::Thursday,
            Day::Fri => Weekday::Friday,
            Day::Sat => Weekday::Saturday,
            Day::Sun => Weekday::Sunday,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    #[serde(default = "all_days")]
    pub days: Vec<Day>,
    /// `HH:MM`, 24-hour clock.
    pub start: String,
    pub end: String,
}

fn all_days() -> Vec<Day> {
    Day::ALL.to_vec()
}

fn parse_hhmm(s: &str) -> Option<Time> {
    let (h, m) = s.trim().split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    Time::new(h.parse().ok()?, m.parse().ok()?, 0, 0).ok()
}

type Interval = (DateTime, DateTime);

impl Window {
    fn validate(&self) -> Vec<String> {
        let mut e = Vec::new();
        if parse_hhmm(&self.start).is_none() {
            e.push(format!("invalid start time `{}` (use HH:MM)", self.start));
        }
        if parse_hhmm(&self.end).is_none() {
            e.push(format!("invalid end time `{}` (use HH:MM)", self.end));
        }
        if self.days.is_empty() {
            e.push("window days must not be empty".into());
        }
        e
    }

    /// Occurrences of this window starting on dates in `[from, to]`.
    fn occurrences(&self, from: Date, to: Date) -> Vec<Interval> {
        let (Some(start), Some(end)) = (parse_hhmm(&self.start), parse_hhmm(&self.end)) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut d = from;
        while d <= to {
            let Ok(next) = d.tomorrow() else { break };
            if self.days.iter().any(|day| day.weekday() == d.weekday()) {
                let s = d.to_datetime(start);
                let e = if end > start {
                    d.to_datetime(end)
                } else {
                    next.to_datetime(end)
                };
                out.push((s, e));
            }
            d = next;
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleCheck {
    Ok,
    OutsideAllowed,
    Reserved,
}

impl Schedule {
    pub fn validate(&self) -> Vec<String> {
        self.allowed
            .iter()
            .chain(&self.reserved)
            .flat_map(Window::validate)
            .collect()
    }

    /// Check a lease interval `[start, start + duration)`, using `local` as
    /// the owner's time zone when the schedule is in local time.
    pub fn check(
        &self,
        start_ts: Timestamp,
        duration: std::time::Duration,
        local: &TimeZone,
    ) -> ScheduleCheck {
        let tz = match self.timezone {
            ScheduleTimezone::Utc => TimeZone::UTC,
            ScheduleTimezone::Local => local.clone(),
        };
        // Convert both ends from absolute time, so DST transitions are respected.
        let start = tz.to_datetime(start_ts);
        let end = tz.to_datetime(add(start_ts, duration));
        let day = |d: Date, f: fn(Date) -> Result<Date, jiff::Error>| f(d).unwrap_or(d);
        let from = day(day(start.date(), Date::yesterday), Date::yesterday);
        let to = day(end.date(), Date::tomorrow);

        let overlaps_reserved = self
            .reserved
            .iter()
            .flat_map(|w| w.occurrences(from, to))
            .any(|(s, e)| s < end && start < e);
        if overlaps_reserved {
            return ScheduleCheck::Reserved;
        }
        if self.allowed.is_empty() {
            return ScheduleCheck::Ok;
        }
        let mut occ: Vec<Interval> = self
            .allowed
            .iter()
            .flat_map(|w| w.occurrences(from, to))
            .collect();
        occ.sort();
        let mut merged: Vec<Interval> = Vec::new();
        for (s, e) in occ {
            match merged.last_mut() {
                Some(last) if s <= last.1 => last.1 = last.1.max(e),
                _ => merged.push((s, e)),
            }
        }
        if merged.iter().any(|(s, e)| *s <= start && end <= *e) {
            ScheduleCheck::Ok
        } else {
            ScheduleCheck::OutsideAllowed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::{TimeZone, offset};
    use std::time::Duration;

    fn utc(y: i16, m: i8, d: i8, h: i8, min: i8) -> Timestamp {
        jiff::civil::date(y, m, d)
            .at(h, min, 0, 0)
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap()
            .timestamp()
    }
    fn win(days: &[Day], s: &str, e: &str) -> Window {
        Window {
            days: days.to_vec(),
            start: s.into(),
            end: e.into(),
        }
    }
    const H: Duration = Duration::from_secs(3600);
    fn zero() -> TimeZone {
        TimeZone::UTC
    }

    #[test]
    fn overnight_window() {
        let s = Schedule {
            timezone: ScheduleTimezone::Utc,
            allowed: vec![win(&Day::ALL, "22:00", "07:00")],
            reserved: vec![],
        };
        // 2026-12-02 is a Wednesday.
        assert_eq!(
            s.check(utc(2026, 12, 2, 23, 0), 2 * H, &zero()),
            ScheduleCheck::Ok
        );
        assert_eq!(
            s.check(utc(2026, 12, 3, 1, 0), 2 * H, &zero()),
            ScheduleCheck::Ok
        );
        assert_eq!(
            s.check(utc(2026, 12, 3, 6, 0), 2 * H, &zero()),
            ScheduleCheck::OutsideAllowed
        );
        assert_eq!(
            s.check(utc(2026, 12, 3, 12, 0), H, &zero()),
            ScheduleCheck::OutsideAllowed
        );
    }

    #[test]
    fn full_day_windows_merge_across_midnight() {
        let s = Schedule {
            timezone: ScheduleTimezone::Utc,
            allowed: vec![win(&Day::ALL, "00:00", "00:00")],
            reserved: vec![],
        };
        assert_eq!(
            s.check(utc(2026, 12, 2, 23, 0), 3 * H, &zero()),
            ScheduleCheck::Ok
        );
    }

    #[test]
    fn reserved_overlap_denies() {
        let s = Schedule {
            timezone: ScheduleTimezone::Utc,
            allowed: vec![],
            reserved: vec![win(&[Day::Wed], "18:00", "21:00")],
        };
        assert_eq!(
            s.check(utc(2026, 12, 2, 17, 0), 2 * H, &zero()),
            ScheduleCheck::Reserved
        );
        assert_eq!(
            s.check(utc(2026, 12, 2, 15, 0), 3 * H, &zero()),
            ScheduleCheck::Ok
        );
    }

    #[test]
    fn local_timezone_uses_offset() {
        let s = Schedule {
            timezone: ScheduleTimezone::Local,
            allowed: vec![win(&Day::ALL, "09:00", "17:00")],
            reserved: vec![],
        };
        let pst = TimeZone::fixed(offset(-8));
        // 18:00 UTC = 10:00 PST
        assert_eq!(s.check(utc(2026, 12, 2, 18, 0), H, &pst), ScheduleCheck::Ok);
        // 03:00 UTC = 19:00 PST previous day
        assert_eq!(
            s.check(utc(2026, 12, 2, 3, 0), H, &pst),
            ScheduleCheck::OutsideAllowed
        );
    }
}

#[cfg(test)]
mod dst_tests {
    use super::*;
    use std::time::Duration;

    /// 2026-11-01 01:30 in New York happens twice; a 1h lease starting at the
    /// first 01:30 (EDT) ends at 01:30 EST in civil time. Evaluated with the
    /// real zone, a 01:00–03:00 window contains it.
    #[test]
    fn respects_dst_with_real_time_zone() {
        let Ok(ny) = TimeZone::get("America/New_York") else {
            return;
        };
        let s = Schedule {
            timezone: ScheduleTimezone::Local,
            allowed: vec![Window {
                days: Day::ALL.to_vec(),
                start: "01:00".into(),
                end: "03:00".into(),
            }],
            reserved: vec![],
        };
        let start: Timestamp = "2026-11-01T05:30:00Z".parse().unwrap(); // 01:30 EDT
        assert_eq!(
            s.check(start, Duration::from_secs(3600), &ny),
            ScheduleCheck::Ok
        );
    }

    #[test]
    fn rejects_malformed_times() {
        assert!(parse_hhmm("7:00").is_none());
        assert!(parse_hhmm("24:00").is_none());
        assert_eq!(parse_hhmm("07:05"), Some(Time::new(7, 5, 0, 0).unwrap()));
    }
}
