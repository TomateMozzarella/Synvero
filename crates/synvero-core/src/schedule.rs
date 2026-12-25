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

/// Computes how many seconds remain until the next scheduled run in the given timezone.
pub fn seconds_until_next_run<Tz: TimeZone>(
    now: DateTime<Tz>,
    hour: u8,
    minute: u8,
    days_of_week: &[u8],
    days_of_month: &[u8],
) -> Option<u64> {
    let naive_now = now.naive_local();
    let next = next_scheduled_naive(naive_now, hour, minute, days_of_week, days_of_month)?;
    let diff = next.signed_duration_since(naive_now).num_seconds();
    Some(diff.max(1) as u64)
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
}
