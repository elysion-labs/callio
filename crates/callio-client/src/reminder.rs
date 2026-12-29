//! Notices when someone speaks although the microphone is muted.

/// Frames of 20 ms after muting that do not count: the end of a sentence.
const GRACE: u32 = 50;
/// Frames with speech until it is no cough: 600 ms.
const SPOKEN: u32 = 30;
/// Frames until the next reminder: 30 s. Who talks to someone beside them knows by then.
const PAUSE: u32 = 1_500;

pub(crate) struct Reminder {
    /// Frames until speech counts.
    wait: u32,
    /// Frames with speech, less those without.
    spoken: u32,
}

impl Default for Reminder {
    fn default() -> Self {
        Self {
            wait: GRACE,
            spoken: 0,
        }
    }
}

impl Reminder {
    /// Takes one frame of the muted microphone. Returns whether to remind the user now.
    pub(crate) fn hear(&mut self, speech: bool) -> bool {
        if self.wait > 0 {
            self.wait -= 1;
            return false;
        }
        self.spoken = if speech {
            self.spoken + 1
        } else {
            self.spoken.saturating_sub(1)
        };
        let due = self.spoken >= SPOKEN;
        if due {
            self.wait = PAUSE;
            self.spoken = 0;
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frames at which a reminder comes.
    fn reminders(frames: u32, speech: impl Fn(u32) -> bool) -> Vec<u32> {
        let mut reminder = Reminder::default();
        (0..frames)
            .filter(|frame| reminder.hear(speech(*frame)))
            .collect()
    }

    #[test]
    fn reminds_soon_and_then_rarely() {
        assert_eq!(reminders(3_000, |_| true), [79, 1_609]);
    }

    #[test]
    fn short_noises_and_the_end_of_a_sentence_do_not_count() {
        assert!(reminders(3_000, |frame| frame < 60).is_empty());
        assert!(reminders(3_000, |frame| frame % 50 < 15).is_empty());
    }

    #[test]
    fn short_gaps_between_words_do_not_start_over() {
        assert_eq!(reminders(200, |frame| frame % 10 < 8).len(), 1);
    }
}
