use chrono::{DateTime, Duration, Local, NaiveTime, TimeZone};

pub fn deadline_find(now: DateTime<Local>, time: NaiveTime) -> DateTime<Local> {
    let today = now.date_naive();
    [Some(today), today.succ_opt()]
        .into_iter()
        .flatten()
        .filter_map(|day| Local.from_local_datetime(&day.and_time(time)).earliest())
        .find(|at| *at > now)
        .or_else(|| now.checked_add_signed(Duration::days(1)))
        .unwrap_or(now)
}

pub fn time_parse(text: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(text, "%H:%M")
        .map_err(|e| format!("{text:?} is not a time of day like 06:30: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: u32, hour: u32, minute: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 3, day, hour, minute, 0)
            .earliest()
            .unwrap()
    }

    fn time(text: &str) -> NaiveTime {
        time_parse(text).unwrap()
    }

    #[test]
    fn a_time_later_today_is_today() {
        assert_eq!(deadline_find(at(10, 9, 0), time("17:30")), at(10, 17, 30));
    }

    #[test]
    fn a_time_already_passed_is_tomorrow() {
        assert_eq!(deadline_find(at(10, 22, 0), time("06:30")), at(11, 6, 30));
    }

    #[test]
    fn the_time_it_is_now_is_tomorrow() {
        assert_eq!(deadline_find(at(10, 6, 30), time("06:30")), at(11, 6, 30));
    }

    #[test]
    fn only_a_time_of_day_is_read() {
        assert!(time_parse("6:30").is_ok());
        for bad in ["", "25:00", "06:30:00", "tomorrow"] {
            assert!(time_parse(bad).is_err(), "{bad}");
        }
        assert_eq!(
            time_parse("25:00").unwrap_err(),
            "\"25:00\" is not a time of day like 06:30: input is out of range"
        );
    }
}
