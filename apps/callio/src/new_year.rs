//! Knows when the year of the sheep begins, by the clock of this device.

use std::{
    sync::atomic::{AtomicI64, Ordering},
    time::Duration,
};

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, TimeDelta};

const YEAR: i32 = 2027;
/// The clock may change and the device may sleep, so it looks at least this often.
const LOOK: Duration = Duration::from_secs(300);
/// Before midnight, to have everything ready.
const AHEAD: Duration = Duration::from_secs(4);
/// Someone whose device wakes up later than this has missed it.
const LATE: TimeDelta = TimeDelta::seconds(60);

/// What tests add to the clock, in milliseconds.
static SHIFT: AtomicI64 = AtomicI64::new(0);

/// For tests: lets the year begin this soon.
pub(crate) fn pretend(ahead: Duration) {
    let real = Local::now().naive_local();
    let ahead = TimeDelta::from_std(ahead).unwrap_or_default();
    let shift = begin() - ahead - real;
    SHIFT.store(shift.num_milliseconds(), Ordering::Relaxed);
}

fn begin() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(YEAR, 1, 1)
        .unwrap_or_default()
        .into()
}

fn now() -> NaiveDateTime {
    Local::now().naive_local() + TimeDelta::milliseconds(SHIFT.load(Ordering::Relaxed))
}

/// Whether it is that year.
pub(crate) fn is_on() -> bool {
    now().year() == YEAR
}

/// What to do next while the app waits for the year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Next {
    /// Look again after this long.
    Look(Duration),
    /// It begins after this long.
    Prepare(Duration),
    /// It has begun long ago.
    Nothing,
}

/// `waited` says that the app was already running before midnight.
pub(crate) fn next(waited: bool) -> Next {
    next_at(now(), waited)
}

fn next_at(now: NaiveDateTime, waited: bool) -> Next {
    let left = begin() - now;
    match left.to_std() {
        Ok(left) if left > AHEAD => Next::Look((left - AHEAD).min(LOOK)),
        Ok(left) => Next::Prepare(left),
        Err(_) if waited && -left < LATE => Next::Prepare(Duration::ZERO),
        Err(_) => Next::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: (i32, u32, u32), time: (u32, u32, u32)) -> NaiveDateTime {
        let day = NaiveDate::from_ymd_opt(day.0, day.1, day.2).unwrap();
        day.and_hms_opt(time.0, time.1, time.2).unwrap()
    }

    #[test]
    fn it_waits_for_midnight_and_comes_once() {
        let eve = (2026, 12, 31);
        let day = (2027, 1, 1);
        assert_eq!(
            next_at(at((2026, 12, 29), (9, 0, 0)), true),
            Next::Look(LOOK)
        );
        let soon = next_at(at(eve, (23, 58, 0)), true);
        assert_eq!(soon, Next::Look(Duration::from_secs(116)));
        let ready = next_at(at(eve, (23, 59, 57)), false);
        assert_eq!(ready, Next::Prepare(Duration::from_secs(3)));
        assert_eq!(
            next_at(at(day, (0, 0, 0)), true),
            Next::Prepare(Duration::ZERO)
        );
        assert_eq!(
            next_at(at(day, (0, 0, 20)), true),
            Next::Prepare(Duration::ZERO)
        );
        // Whoever starts the app then, or wakes the device later, has missed it.
        assert_eq!(next_at(at(day, (0, 0, 20)), false), Next::Nothing);
        assert_eq!(next_at(at(day, (0, 2, 0)), true), Next::Nothing);
    }
}
