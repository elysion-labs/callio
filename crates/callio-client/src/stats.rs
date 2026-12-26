//! What the voice thread measures about itself during a call, for the log.

use std::{
    fmt,
    time::{Duration, Instant},
};

use callio_voice::{PlayoutReport, StepTimes};
use tracing::info;

/// How often a call writes what it measured.
pub(crate) const PERIOD: Duration = Duration::from_secs(10);
/// Over this, a pause of the voice thread uses up half of what is ready to play.
const LATE: Duration = Duration::from_millis(20);

/// How long something takes that happens again and again.
#[derive(Debug, Default)]
pub(crate) struct Timing {
    count: u32,
    total: Duration,
    longest: Duration,
}

impl Timing {
    pub(crate) fn add(&mut self, time: Duration) {
        self.count += 1;
        self.total += time;
        self.longest = self.longest.max(time);
    }
}

/// Mean, longest and count.
impl fmt::Display for Timing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mean = self.total.checked_div(self.count).unwrap_or_default();
        let ms = |time: Duration| time.as_secs_f32() * 1_000.0;
        write!(
            f,
            "{:.2}/{:.2}ms*{}",
            ms(mean),
            ms(self.longest),
            self.count
        )
    }
}

/// One period of a call.
#[derive(Debug)]
pub(crate) struct Stats {
    since: Instant,
    turned: Instant,
    /// The longest time between two turns of the thread.
    pause: Duration,
    late: u32,
    /// Processing and encoding a frame of the microphone.
    pub(crate) capture: Timing,
    /// Its steps together.
    pub(crate) steps: StepTimes,
    /// From a packet's arrival to its speaker's buffer.
    pub(crate) arrival: Timing,
    /// Decoding and mixing a frame.
    pub(crate) playback: Timing,
    /// How often nothing was left for the output device to play.
    pub(crate) underruns: u32,
    pub(crate) sent: u32,
    pub(crate) received: u32,
    /// Packets that could not be read or sent.
    pub(crate) refused: u32,
}

impl Default for Stats {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            since: now,
            turned: now,
            pause: Duration::ZERO,
            late: 0,
            capture: Timing::default(),
            steps: StepTimes::default(),
            arrival: Timing::default(),
            playback: Timing::default(),
            underruns: 0,
            sent: 0,
            received: 0,
            refused: 0,
        }
    }
}

impl Stats {
    /// Another turn of the voice thread begins.
    pub(crate) fn turn(&mut self, now: Instant) {
        let pause = now.saturating_duration_since(self.turned);
        self.turned = now;
        self.pause = self.pause.max(pause);
        self.late += u32::from(pause > LATE);
    }

    pub(crate) fn is_due(&self) -> bool {
        self.turned.saturating_duration_since(self.since) >= PERIOD
    }

    /// Adds what the steps of the microphone took since the last report.
    pub(crate) fn add_steps(&mut self, more: StepTimes) {
        let steps = &mut self.steps;
        steps.render += more.render;
        steps.echo += more.echo;
        steps.noise += more.noise;
        steps.level += more.level;
        steps.speech += more.speech;
        steps.encode += more.encode;
    }

    /// Writes the period to the log and begins the next one. `speakers` have numbers
    /// instead of names.
    pub(crate) fn report(&mut self, speakers: &[(u32, PlayoutReport)]) {
        let last = std::mem::take(self);
        let frames = last.capture.count.max(1);
        let each = |step: Duration| format!("{:.2}", (step / frames).as_secs_f32() * 1_000.0);
        info!(
            seconds = (last.turned - last.since).as_secs(),
            pause_ms = last.pause.as_millis(),
            late = last.late,
            capture = %last.capture,
            render_ms = each(last.steps.render),
            echo_ms = each(last.steps.echo),
            noise_ms = each(last.steps.noise),
            level_ms = each(last.steps.level),
            speech_ms = each(last.steps.speech),
            encode_ms = each(last.steps.encode),
            arrival = %last.arrival,
            playback = %last.playback,
            underruns = last.underruns,
            sent = last.sent,
            received = last.received,
            refused = last.refused,
            speakers = speakers.len(),
            "voice"
        );
        for (number, report) in speakers {
            if report.packets > 0 {
                speaker(&number.to_string(), report);
            }
        }
    }
}

/// Writes how the packets of one speaker came, or of the music.
pub(crate) fn speaker(who: &str, report: &PlayoutReport) {
    info!(
        who,
        packets = report.packets,
        late_ms = report.late_ms,
        target_ms = report.target_ms,
        waited_ms = report.waited_ms,
        discarded = report.discarded,
        concealed_ms = report.concealed_ms,
        sped_up_ms = report.sped_up_ms,
        slowed_down_ms = report.slowed_down_ms,
        "speaker"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timings_tell_mean_longest_and_count() {
        let mut timing = Timing::default();
        assert_eq!(timing.to_string(), "0.00/0.00ms*0");
        timing.add(Duration::from_millis(1));
        timing.add(Duration::from_millis(4));
        assert_eq!(timing.to_string(), "2.50/4.00ms*2");
    }

    #[test]
    fn counts_long_pauses_and_begins_again_after_a_report() {
        let mut stats = Stats::default();
        let start = stats.since;
        stats.turn(start + Duration::from_millis(4));
        assert_eq!((stats.late, stats.is_due()), (0, false));
        stats.turn(start + Duration::from_millis(60));
        assert_eq!((stats.late, stats.pause.as_millis()), (1, 56));
        stats.turn(start + PERIOD);
        assert!(stats.is_due());
        stats.report(&[(1, PlayoutReport::default())]);
        assert_eq!((stats.late, stats.is_due()), (0, false));
    }
}
