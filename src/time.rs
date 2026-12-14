// Times are epoch milliseconds; days and wall-clock times are local.
use chrono::{DateTime, Datelike, Days, Duration, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, SecondsFormat, TimeZone};

pub const DAY: i64 = 86_400_000;

pub fn now() -> i64 {
    Local::now().timestamp_millis()
}

fn local(ms: i64) -> DateTime<Local> {
    DateTime::from_timestamp_millis(ms).unwrap_or_default().with_timezone(&Local)
}

/// A wall-clock time in `tz` as epoch ms; a time inside a DST gap moves forward an hour.
fn at_in<Tz: TimeZone>(tz: &Tz, t: NaiveDateTime) -> Option<i64> {
    tz.from_local_datetime(&t).earliest().or_else(|| tz.from_local_datetime(&(t + Duration::hours(1))).earliest()).map(|d| d.timestamp_millis())
}

/// A local wall-clock time as epoch ms; a time inside a DST gap moves forward an hour.
pub fn at_local(t: NaiveDateTime) -> i64 {
    at_in(&Local, t).unwrap_or(0)
}

/// `n` calendar days after `ms` in `tz` (before, when negative), at the same wall-clock time, so a day across a DST
/// change is 23 or 25 hours rather than 24.
fn add_days_in<Tz: TimeZone>(tz: &Tz, ms: i64, n: i64) -> Option<i64> {
    let t = DateTime::from_timestamp_millis(ms)?.with_timezone(tz).naive_local();
    let date = if n >= 0 { t.date().checked_add_days(Days::new(n as u64))? } else { t.date().checked_sub_days(Days::new(n.unsigned_abs()))? };
    at_in(tz, date.and_time(t.time()))
}

/// `n` calendar days after `ms` (before, when negative), at the same local wall-clock time.
pub fn add_days(ms: i64, n: i64) -> i64 {
    add_days_in(&Local, ms, n).unwrap_or(ms)
}

pub fn start_of_day(ms: i64) -> i64 {
    at_local(local(ms).date_naive().and_time(NaiveTime::MIN))
}

/// The wall-clock time (hour, minute) on the local day of `ms`, safe across DST.
pub fn at_time_on(ms: i64, (h, m): (u32, u32)) -> i64 {
    at_local(local(ms).date_naive().and_hms_opt(h, m, 0).unwrap_or_default())
}

/// The next local midnight after `ms`, safe across DST.
pub fn next_day(ms: i64) -> i64 {
    at_local((local(ms).date_naive() + Duration::days(1)).and_time(NaiveTime::MIN))
}

pub fn fmt_when(ms: i64) -> String {
    local(ms).format("%a %-d %b, %H:%M").to_string()
}

pub fn fmt_day(ms: i64) -> String {
    local(ms).format("%a %-d %b").to_string()
}

/// Local wall-clock time that parse_when reads back exactly: "2026-10-31T09:30:00".
pub fn fmt_local_iso(ms: i64) -> String {
    local(ms).format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn fmt_hm(ms: i64) -> String {
    local(ms).format("%H:%M").to_string()
}

/// Whether the local day of `ms` is a workday in `days` (Monday first).
pub fn is_workday_in(ms: i64, days: &[bool; 7]) -> bool {
    days[local(ms).weekday().num_days_from_monday() as usize]
}

pub fn hour(ms: i64) -> u32 {
    chrono::Timelike::hour(&local(ms))
}

/// The local day of the month, 1-31.
pub fn day_of_month(ms: i64) -> u32 {
    local(ms).day()
}

/// The local midnights of the last `n` days, oldest first, today last.
pub fn last_days(n: usize, now: i64) -> Vec<i64> {
    let mut days = vec![start_of_day(now)];
    while days.len() < n {
        days.push(start_of_day(days[days.len() - 1] - 1));
    }
    days.reverse();
    days
}

/// UTC, for git.
pub fn iso(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms).unwrap_or_default().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Local time with its offset, like every other time Claude sees: "2026-10-26T00:00:00.000+01:00".
pub fn iso_local(ms: i64) -> String {
    local(ms).to_rfc3339_opts(SecondsFormat::Millis, false)
}

/// Local date and time for a file name: "20261026-093000".
pub fn stamp(ms: i64) -> String {
    local(ms).format("%Y%m%d-%H%M%S").to_string()
}

/// The local date alone: "2026-10-26".
pub fn iso_date(ms: i64) -> String {
    local(ms).format("%Y-%m-%d").to_string()
}

/// A time the board can show as a real date: years 1000 to 9999.
fn in_range(ms: i64, input: &str) -> Result<i64, String> {
    in_range_in(&Local, ms, input)
}

/// in_range, with the year counted on the calendar of `tz` (the local one), not UTC's.
fn in_range_in<Tz: TimeZone>(tz: &Tz, ms: i64, input: &str) -> Result<i64, String> {
    match DateTime::from_timestamp_millis(ms).map(|d| d.with_timezone(tz)) {
        Some(d) if (1000..=9999).contains(&d.year()) => Ok(ms),
        _ => Err(format!("\"{input}\" is too far away (years 1000-9999 only)")),
    }
}

/// RFC 3339 with or without seconds: "2026-12-31T09:30:00Z", "2026-12-31T09:30Z", "2026-12-31T09:30+01:00".
fn rfc3339(input: &str) -> Option<i64> {
    let s = input.trim().to_uppercase();
    DateTime::parse_from_rfc3339(&s)
        .ok()
        .or_else(|| {
            let s = s.strip_suffix('Z').map_or(s.clone(), |s| format!("{s}+00:00"));
            DateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M%:z").ok()
        })
        .map(|d| d.timestamp_millis())
}

/// "+14d" or "in 2 weeks": counted from a moment rather than naming a day.
pub fn is_relative(input: &str) -> bool {
    let s = input.trim().to_lowercase();
    s.starts_with('+') || s.starts_with("in ")
}

/// ISO ("2026-10-31", "2026-10-31T09:30"), "+30m" / "in 2h" / "+3d" / "+2w" / "+1mo", "today", "tomorrow", weekday
/// names, "next fri", "eow" (the last workday of this week) and "eom" (the last day of this month), each with an
/// optional time ("9:30", "5pm"). A date with no time means the configured end of day.
pub fn parse_when(input: &str, now: i64) -> Result<i64, String> {
    parse_when_eod(input, now, crate::config::get().end_of_day)
}

/// parse_when, with a date that has no time meaning `eod` (hour, minute).
pub fn parse_when_eod(input: &str, now: i64, eod: (u32, u32)) -> Result<i64, String> {
    let s = input.trim().to_lowercase();
    if let Some(r) = relative(&s, now) {
        return r.ok_or_else(|| format!("\"{input}\" is too far away")).and_then(|ms| in_range(ms, input));
    }
    let today = local(now).date_naive();
    let mut words: Vec<&str> = s.split_whitespace().filter(|w| *w != "at").collect();
    // "next fri" is that day in next week (weeks start on Monday)
    let next = words.len() > 1 && words[0] == "next" && weekday(words[1]).is_some();
    if next {
        words.remove(0);
    }
    let mut day = None;
    let mut named = false;
    if let Some(&first) = words.first() {
        // "2026-10-31t09:30" carries its time after the t
        let (d, time) = match first.split_once('t') {
            Some((d, t)) if is_date(d) => (d, Some(t)),
            _ => (first, None),
        };
        day = match d {
            "today" => Some(today),
            "tomorrow" | "tmrw" => Some(today + Duration::days(1)),
            "eow" => {
                // the last workday of this Monday-to-Sunday week; once it has gone by (a weekend), next week's
                let monday = today - Duration::days(today.weekday().num_days_from_monday() as i64);
                let work = crate::config::get().workdays;
                let last = (0..7).rev().find(|&i| work[i]).unwrap_or(4) as i64;
                let d = monday + Duration::days(last);
                Some(if d < today { d + Duration::days(7) } else { d })
            }
            "eom" => today.checked_add_months(Months::new(1)).and_then(|d| d.with_day(1)).map(|d| d - Duration::days(1)),
            _ if is_date(d) => NaiveDate::parse_from_str(d, "%Y-%m-%d").ok(),
            _ => weekday(d).map(|want| {
                named = true;
                let ahead = if next {
                    7 - today.weekday().num_days_from_monday() as i64 + (want + 6) % 7
                } else {
                    (want + 7 - today.weekday().num_days_from_sunday() as i64) % 7
                };
                today + Duration::days(ahead)
            }),
        };
        if day.is_some() {
            words.remove(0);
            words.extend(time.filter(|t| !t.is_empty()));
        }
    }
    let time = words.concat();
    if day.is_some() || !time.is_empty() {
        // a date with no time means "by end of the workday"
        if let Some((h, m)) = if time.is_empty() { Some(eod) } else { clock(&time) } {
            let date = day.unwrap_or(today);
            let t = at_local(date.and_hms_opt(h, m, 0).unwrap_or_default());
            // a bare time, or today's own weekday name, that has already gone by means its next turn
            let later = if day.is_none() {
                1
            } else if named && !next {
                7
            } else {
                0
            };
            let t = if later > 0 && t <= now { at_local((date + Duration::days(later)).and_hms_opt(h, m, 0).unwrap_or_default()) } else { t };
            return in_range(t, input);
        }
    }
    rfc3339(input)
        .or_else(|| NaiveDateTime::parse_from_str(input.trim(), "%Y-%m-%dT%H:%M:%S").ok().map(at_local))
        .ok_or_else(|| format!("can't read the date/time \"{input}\" (try 2026-10-31, tomorrow 9:30, fri, next fri, eow, eom, +2h, +2w, +1mo)"))
        .and_then(|ms| in_range(ms, input))
}

fn is_date(s: &str) -> bool {
    s.len() == 10 && s.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
}

/// A whole weekday name ("fri", "friday", "tues") as days from Sunday; "month" or "monsoon" is not Monday.
fn weekday(s: &str) -> Option<i64> {
    const NAMES: [&[&str]; 7] = [
        &["sun", "sunday"],
        &["mon", "monday"],
        &["tue", "tues", "tuesday"],
        &["wed", "weds", "wednesday"],
        &["thu", "thur", "thurs", "thursday"],
        &["fri", "friday"],
        &["sat", "saturday"],
    ];
    NAMES.iter().position(|n| n.contains(&s)).map(|i| i as i64)
}

/// "+30m", "in 2h" → that long after `now`; "+3d", "+2w" → calendar days, at the same wall-clock time across DST.
/// None when it isn't relative; Some(None) when it is, but lands out of range.
fn relative(s: &str, now: i64) -> Option<Option<i64>> {
    let rest = s.strip_prefix('+').or_else(|| s.strip_prefix("in "))?.trim_start();
    let (n, unit) = rest.split_at(rest.find(|c: char| !c.is_ascii_digit())?);
    if n.is_empty() {
        return None;
    }
    let (ms, days) = match unit.trim_start() {
        "m" | "min" | "mins" | "minute" | "minutes" => (60_000, 0),
        "h" | "hr" | "hrs" | "hour" | "hours" => (3_600_000, 0),
        "d" | "day" | "days" => (0, 1),
        "w" | "wk" | "wks" | "week" | "weeks" => (0, 7),
        // calendar months at the same wall-clock time; the 31st lands on a shorter month's last day
        "mo" | "mos" | "month" | "months" => {
            let Ok(n) = n.parse::<u32>() else { return Some(None) };
            return Some(local(now).checked_add_months(Months::new(n)).map(|d| d.timestamp_millis()));
        }
        _ => return None,
    };
    let Ok(n) = n.parse::<i64>() else { return Some(None) };
    Some(if days > 0 { n.checked_mul(days).and_then(|d| add_days_in(&Local, now, d)) } else { n.checked_mul(ms).and_then(|d| now.checked_add(d)) })
}

/// "9", "9:30", "5pm", "12am" → (hour, minute).
fn clock(s: &str) -> Option<(u32, u32)> {
    let (s, pm) = match (s.strip_suffix("am"), s.strip_suffix("pm")) {
        (Some(x), _) => (x, Some(false)),
        (_, Some(x)) => (x, Some(true)),
        _ => (s, None),
    };
    let (h, m) = s.split_once(':').unwrap_or((s, "00"));
    if h.is_empty() || h.len() > 2 || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (mut h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    match pm {
        Some(true) if h < 12 => h += 12,
        Some(false) if h == 12 => h = 0,
        _ => {}
    }
    (h <= 23 && m <= 59).then_some((h, m))
}

#[cfg(test)]
pub fn at(s: &str) -> i64 {
    at_local(NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_without_seconds_reads_and_the_year_range_is_local() {
        let utc = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().timestamp_millis();
        assert_eq!(parse_when("2026-12-31T09:30Z", 0), Ok(utc("2026-12-31T09:30:00Z")));
        assert_eq!(parse_when("2026-12-31t09:30z", 0), Ok(utc("2026-12-31T09:30:00Z")));
        assert_eq!(parse_when("2026-12-31T09:30+01:00", 0), Ok(utc("2026-12-31T08:30:00Z")));
        assert_eq!(parse_when("2026-12-31T09:30:15Z", 0), Ok(utc("2026-12-31T09:30:15Z")));
        // 23:30 on 31 Dec 9999 in New York is already 10000 in UTC, but it's 9999 on the clock the user reads
        let late = utc("9999-12-31T23:30:00-05:00");
        assert_eq!(in_range_in(&FixedOffset::west_opt(5 * 3600).unwrap(), late, "x"), Ok(late));
        assert!(in_range_in(&FixedOffset::east_opt(0).unwrap(), late, "x").is_err());
        assert!(in_range_in(&FixedOffset::east_opt(0).unwrap(), i64::MAX, "x").is_err()); // past any calendar, not 1970
    }
    use chrono::{FixedOffset, MappedLocalTime};

    /// A made-up zone like London in 2026: UTC+0, and UTC+1 from 29 Mar 01:00 UTC to 25 Oct 01:00 UTC.
    /// Tests can't set the process's zone on every OS, so the DST arithmetic is checked here.
    #[derive(Clone, Copy, Debug)]
    struct Dst;
    fn utc(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }
    impl TimeZone for Dst {
        type Offset = FixedOffset;
        fn from_offset(_: &FixedOffset) -> Self {
            Dst
        }
        fn offset_from_local_date(&self, d: &NaiveDate) -> MappedLocalTime<FixedOffset> {
            self.offset_from_local_datetime(&d.and_time(NaiveTime::MIN))
        }
        fn offset_from_local_datetime(&self, t: &NaiveDateTime) -> MappedLocalTime<FixedOffset> {
            let (winter, summer) = (FixedOffset::east_opt(0).unwrap(), FixedOffset::east_opt(3600).unwrap());
            let fits = |o: FixedOffset| self.offset_from_utc_datetime(&(*t - Duration::seconds(o.local_minus_utc() as i64))) == o;
            match (fits(summer), fits(winter)) {
                (true, true) => MappedLocalTime::Ambiguous(summer, winter),
                (true, false) => MappedLocalTime::Single(summer),
                (false, true) => MappedLocalTime::Single(winter),
                (false, false) => MappedLocalTime::None,
            }
        }
        fn offset_from_utc_date(&self, d: &NaiveDate) -> FixedOffset {
            self.offset_from_utc_datetime(&d.and_time(NaiveTime::MIN))
        }
        fn offset_from_utc_datetime(&self, t: &NaiveDateTime) -> FixedOffset {
            FixedOffset::east_opt(if *t >= utc("2026-03-29T01:00") && *t < utc("2026-10-25T01:00") { 3600 } else { 0 }).unwrap()
        }
    }

    #[test]
    fn parse_when_reads_the_short_forms() {
        let now = at("2026-10-28T10:00"); // a Wednesday
        assert_eq!(parse_when("fri", now), Ok(at("2026-10-30T18:00")));
        assert_eq!(parse_when("tomorrow 9:30", now), Ok(at("2026-10-29T09:30")));
        assert_eq!(parse_when("+2h", now), Ok(at("2026-10-28T12:00")));
        assert_eq!(parse_when("9am", now), Ok(at("2026-10-29T09:00"))); // already past today, so tomorrow
        assert_eq!(parse_when("fri at 5 pm", now), Ok(at("2026-10-30T17:00")));
        assert_eq!(parse_when("2026-10-31T09:30", now), Ok(at("2026-10-31T09:30")));
        assert_eq!(parse_when("2026-11-02", now), Ok(at("2026-11-02T18:00")));
        assert!(parse_when("someday", now).is_err());
        assert!(parse_when("25:00", now).is_err());
    }

    #[test]
    fn weekday_names_are_whole_words_and_never_in_the_past() {
        let wed = at("2026-10-28T10:00");
        assert_eq!(parse_when("monday", wed), Ok(at("2026-11-02T18:00")));
        assert_eq!(parse_when("tues", wed), Ok(at("2026-11-03T18:00")));
        for word in ["month", "monthly", "monsoon", "friend", "sunny"] {
            assert!(parse_when(word, wed).is_err(), "{word}");
        }
        let fri_evening = at("2026-10-30T19:00");
        assert_eq!(parse_when("fri", fri_evening), Ok(at("2026-11-06T18:00"))); // 18:00 today has gone by
        assert_eq!(parse_when("fri 9pm", fri_evening), Ok(at("2026-10-30T21:00"))); // still ahead today
        assert_eq!(parse_when("today", fri_evening), Ok(at("2026-10-30T18:00"))); // today means today
    }

    #[test]
    fn next_weekday_and_weeks() {
        let wed = at("2026-10-28T10:00");
        assert_eq!(parse_when("next fri", wed), Ok(at("2026-11-06T18:00"))); // Friday of next week
        assert_eq!(parse_when("next mon 9am", wed), Ok(at("2026-11-02T09:00")));
        assert_eq!(parse_when("+2w", wed), Ok(at("2026-11-11T10:00")));
        assert_eq!(parse_when("in 1 week", wed), Ok(at("2026-11-04T10:00")));
        assert_eq!(parse_when("+3d", wed), Ok(at("2026-10-31T10:00")));
    }

    #[test]
    fn months_end_of_week_and_end_of_month() {
        let wed = at("2026-10-28T10:00");
        assert_eq!(parse_when("+1mo", wed), Ok(at("2026-11-28T10:00")));
        assert_eq!(parse_when("in 2 months", wed), Ok(at("2026-12-28T10:00")));
        assert_eq!(parse_when("+1mo", at("2027-01-31T10:00")), Ok(at("2027-02-28T10:00"))); // a shorter month's last day
        assert_eq!(parse_when("+1m", wed), Ok(wed + 60_000)); // m is still minutes
        assert_eq!(parse_when("eow", wed), Ok(at("2026-10-30T18:00"))); // Friday, with a Monday-to-Friday week
        assert_eq!(parse_when("eow", at("2026-10-31T10:00")), Ok(at("2026-11-06T18:00"))); // Saturday: next week's
        assert_eq!(parse_when("eom 9am", wed), Ok(at("2026-10-31T09:00")));
        assert_eq!(parse_when("eom", at("2026-12-14T10:00")), Ok(at("2026-12-31T18:00")));
        assert!(parse_when("+99999999mo", wed).is_err());
    }

    #[test]
    fn huge_or_far_values_are_refused_not_wrapped() {
        let now = at("2026-10-28T10:00");
        for bad in ["+999999999999d", "+99999999999999999999h", "+9223372036854775807m", "+5000000w", "9999999-01-01", "0001-01-01"] {
            assert!(parse_when(bad, now).is_err(), "{bad}");
        }
        assert!(parse_when("9999-12-31", now).is_ok());
    }

    #[test]
    fn calendar_days_keep_the_wall_clock_across_dst() {
        let ms = |s: &str| at_in(&Dst, utc(s)).unwrap();
        let h = 3_600_000;
        // spring forward: Thu 26 Mar midnight + 7 days is Thu 2 Apr midnight, one hour short of 7 × 24 h
        assert_eq!(add_days_in(&Dst, ms("2026-03-26T00:00"), 7), Some(ms("2026-04-02T00:00")));
        assert_eq!(ms("2026-04-02T00:00") - ms("2026-03-26T00:00"), 7 * DAY - h);
        // a week window ending on 2 Apr starts on 27 Mar at midnight, not on the 26th at 23:00
        assert_eq!(add_days_in(&Dst, ms("2026-04-02T00:00"), -6), Some(ms("2026-03-27T00:00")));
        // fall back: +1d at 09:00 on Sat 24 Oct is 09:00 on Sunday, 25 hours later
        assert_eq!(add_days_in(&Dst, ms("2026-10-24T09:00"), 1), Some(ms("2026-10-24T09:00") + 25 * h));
        // a time in the spring gap moves forward an hour
        assert_eq!(ms("2026-03-29T01:30"), ms("2026-03-29T02:30"));
    }

    #[test]
    fn a_date_with_no_time_means_the_configured_end_of_day() {
        let wed = at("2026-10-28T10:00");
        assert_eq!(parse_when_eod("fri", wed, (17, 30)), Ok(at("2026-10-30T17:30")));
        assert_eq!(parse_when_eod("2026-11-02", wed, (9, 0)), Ok(at("2026-11-02T09:00")));
        assert_eq!(parse_when_eod("fri 8am", wed, (17, 30)), Ok(at("2026-10-30T08:00"))); // a time given wins
        // "today" after an early end of day is still today; a weekday name that's today and gone by is next week's
        assert_eq!(parse_when_eod("wed", wed, (9, 0)), Ok(at("2026-11-04T09:00")));
        assert_eq!(parse_when("fri", wed), Ok(at("2026-10-30T18:00"))); // the default is 18:00
    }

    #[test]
    fn workdays_follow_the_given_week() {
        let (fri, sat, sun) = (at("2026-10-30T12:00"), at("2026-10-31T12:00"), at("2026-11-01T12:00"));
        let default = crate::config::get().workdays;
        assert!(is_workday_in(fri, &default) && !is_workday_in(sat, &default) && !is_workday_in(sun, &default)); // Mon–Fri by default
        let sun_to_thu = [true, true, true, true, false, false, true];
        assert!(!is_workday_in(fri, &sun_to_thu) && !is_workday_in(sat, &sun_to_thu) && is_workday_in(sun, &sun_to_thu));
    }
}
