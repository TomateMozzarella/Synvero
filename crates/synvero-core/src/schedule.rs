use chrono::{DateTime, Datelike, Duration, NaiveDateTime, NaiveTime, TimeZone};

/// Computes the next local occurrence strictly after `now` for a calendar schedule.
///
/// - `hour`: `0..=23` (clamped if out of range)
/// - `minute`: `0..=59` (clamped if out of range)
/// - `days_of_week`: ISO weekday numbers `1` (Mon) .. `7` (Sun); empty = any weekday
/// - `days_of_month`: `1..=31`; empty = any day of the month
pub fn next_scheduled_naive(
    now: NaiveDateTime,
    hour: u8,
    minute: u8,
    days_of_week: &[u8],
    days_of_month: &[u8],
) -> Option<NaiveDateTime> {
    let target_time = NaiveTime::from_hms_opt(u32::from(hour.min(23)), u32::from(minute.min(59)), 0)?;
    let start_date = now.date();

    // Search up to 400 days ahead to safely cover leap years and month-end schedules (e.g. 31st).
    for offset in 0..=400 {
        let date = start_date + Duration::days(offset);
        let candidate = date.and_time(target_time);
        if candidate <= now {
            continue;
        }
        if !days_of_week.is_empty() {
            let wd = date.weekday().number_from_monday() as u8;
            if !days_of_week.contains(&wd) {
                continue;
            }
        }
        if !days_of_month.is_empty() {
            let dom = date.day() as u8;
            if !days_of_month.contains(&dom) {
                continue;
            }
        }
        return Some(candidate);
    }
    None
}

/// Computes the next timezone-aware UTC occurrence strictly after `now`, handling DST
/// spring-forward gaps and fall-back ambiguities safely (P2-02).
pub fn next_scheduled_utc<Tz: TimeZone>(
    now: DateTime<Tz>,
    hour: u8,
    minute: u8,
    days_of_week: &[u8],
    days_of_month: &[u8],
) -> Option<chrono::DateTime<chrono::Utc>> {
    let target_time =
        NaiveTime::from_hms_opt(u32::from(hour.min(23)), u32::from(minute.min(59)), 0)?;
    let tz = now.timezone();
    let now_utc = now.with_timezone(&chrono::Utc);
    let start_date = now.date_naive();

    for offset in 0..=400 {
        let date = start_date + Duration::days(offset);
        if !days_of_week.is_empty() {
            let wd = date.weekday().number_from_monday() as u8;
            if !days_of_week.contains(&wd) {
                continue;
            }
        }
        if !days_of_month.is_empty() {
            let dom = date.day() as u8;
            if !days_of_month.contains(&dom) {
                continue;
            }
        }
        let naive = date.and_time(target_time);
        let mapped = match tz.from_local_datetime(&naive) {
            chrono::LocalResult::Single(dt) => Some(dt.with_timezone(&chrono::Utc)),
            chrono::LocalResult::Ambiguous(earliest, latest) => {
                let e_utc = earliest.with_timezone(&chrono::Utc);
                if e_utc > now_utc {
                    Some(e_utc)
                } else {
                    Some(latest.with_timezone(&chrono::Utc))
                }
            }
            chrono::LocalResult::None => {
                // Spring-forward DST gap: advance by 1 hour to the first valid local instant.
                let shifted = naive + Duration::hours(1);
                tz.from_local_datetime(&shifted)
                    .earliest()
                    .map(|dt| dt.with_timezone(&chrono::Utc))
            }
        };
        if let Some(candidate_utc) = mapped {
            if candidate_utc > now_utc {
                return Some(candidate_utc);
            }
        }
    }
    None
}

/// Computes how many whole seconds remain until the next scheduled run in the given timezone.
/// Rounds sub-second remainders UP (ceil) so timers never wake early and double-fire (P2-02).
pub fn seconds_until_next_run<Tz: TimeZone>(
    now: DateTime<Tz>,
    hour: u8,
    minute: u8,
    days_of_week: &[u8],
    days_of_month: &[u8],
) -> Option<u64> {
    let now_utc = now.with_timezone(&chrono::Utc);
    let next_utc = next_scheduled_utc(now, hour, minute, days_of_week, days_of_month)?;
    let diff_ms = next_utc.signed_duration_since(now_utc).num_milliseconds();
    let secs_ceil = (diff_ms.max(1) + 999) / 1000;
    Some(secs_ceil.max(1) as u64)
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    #[test]
    fn daily_schedule_picks_same_day_or_tomorrow() {
        let morning = NaiveDate::from_ymd_opt(2026, 12, 25)
            .unwrap()
            .and_hms_opt(8, 30, 0)
            .unwrap();
        let next = next_scheduled_naive(morning, 21, 0, &[], &[]).unwrap();
        assert_eq!(next.date(), NaiveDate::from_ymd_opt(2026, 12, 25).unwrap());
        assert_eq!(next.time(), NaiveTime::from_hms_opt(21, 0, 0).unwrap());

        let late = NaiveDate::from_ymd_opt(2026, 12, 25)
            .unwrap()
            .and_hms_opt(22, 0, 0)
            .unwrap();
        let next_day = next_scheduled_naive(late, 21, 0, &[], &[]).unwrap();
        assert_eq!(
            next_day.date(),
            NaiveDate::from_ymd_opt(2026, 12, 26).unwrap()
        );
    }

    #[test]
    fn weekday_schedule_skips_weekend() {
        // 2026-12-25 is a Friday (weekday 5).
        let friday_night = NaiveDate::from_ymd_opt(2026, 12, 25)
            .unwrap()
            .and_hms_opt(22, 0, 0)
            .unwrap();
        let next = next_scheduled_naive(friday_night, 9, 0, &[1, 2, 3, 4, 5], &[]).unwrap();
        // Should jump to Monday 2026-12-28.
        assert_eq!(next.date(), NaiveDate::from_ymd_opt(2026, 12, 28).unwrap());
    }

    #[test]
    fn day_of_month_schedule_advances_to_matching_day() {
        let mid_month = NaiveDate::from_ymd_opt(2026, 12, 16)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let next = next_scheduled_naive(mid_month, 3, 15, &[], &[1, 15]).unwrap();
        assert_eq!(next.date(), NaiveDate::from_ymd_opt(2027, 1, 1).unwrap());
    }

    #[test]
    fn p2_02_seconds_until_next_run_rounds_up_subsecond_remainders() {
        // 08:59:58.200 UTC -> 1.8 seconds before 09:00:00 UTC must wait 2s, never 1s.
        let dt = chrono::Utc
            .with_ymd_and_hms(2026, 12, 30, 8, 59, 58)
            .unwrap()
            + Duration::milliseconds(200);
        let secs = seconds_until_next_run(dt, 9, 0, &[], &[]).unwrap();
        assert_eq!(secs, 2, "sub-second remainder must round up to prevent early/duplicate fire");
    }
}
