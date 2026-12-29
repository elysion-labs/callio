//! A short show with fireworks: when what happens, and how it sounds. The interface
//! draws it by the same times.

use fastrand::Rng;

use crate::{
    impact::{baa, blast, chime, crackle, thud},
    synth::{Clip, Filter, Wave, fading, held, noise},
};

/// How long all of it takes, in seconds.
pub const LENGTH: f32 = 12.5;
/// When the sheep comes running.
pub const RUN: f32 = 0.4;
/// When it leaps and calls.
pub const LEAP: f32 = 3.0;
/// When the scrolls unroll, one after the other.
pub const SCROLLS: [f32; 3] = [3.9, 4.4, 4.9];
/// When it calls again.
pub const LAST_CALL: f32 = 10.2;
/// From here to each hop of the dance.
pub const BEAT: f32 = 0.6;
/// How long a rocket rises before it bursts.
pub const RISE: f32 = 0.9;

/// A rocket.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shell {
    /// Where it bursts, as shares of the width and the height.
    pub at: (f32, f32),
    /// When it bursts, in seconds.
    pub burst: f32,
    /// How large it is, about 1.
    pub size: f32,
}

const fn shell(burst: f32, x: f32, y: f32, size: f32) -> Shell {
    Shell {
        at: (x, y),
        burst,
        size,
    }
}

/// Every rocket. Three greet, some join the dance, and many end it.
pub const SHELLS: [Shell; 14] = [
    shell(1.1, 0.26, 0.3, 0.9),
    shell(1.9, 0.74, 0.24, 1.0),
    shell(2.7, 0.5, 0.2, 1.2),
    shell(4.2, 0.2, 0.36, 0.8),
    shell(5.4, 0.78, 0.32, 1.0),
    shell(6.2, 0.34, 0.2, 1.0),
    shell(7.0, 0.64, 0.4, 0.8),
    shell(7.7, 0.18, 0.22, 1.0),
    shell(8.4, 0.84, 0.2, 0.9),
    shell(9.1, 0.5, 0.3, 1.1),
    shell(9.6, 0.24, 0.26, 1.1),
    shell(9.9, 0.76, 0.28, 1.1),
    shell(10.3, 0.5, 0.18, 1.5),
    shell(10.7, 0.36, 0.42, 0.8),
];

/// The whole sound in mono.
#[must_use]
pub fn samples() -> Vec<f32> {
    let random = &mut Rng::with_seed(2_027);
    let mut clip = Clip::default();
    for shell in SHELLS {
        rocket(&mut clip, random, shell.burst - RISE);
        blast(&mut clip, random, shell.burst, 0.55 * shell.size, 0.32);
        crackle(&mut clip, random, shell.burst + 0.35, 0.8);
    }
    // Hooves.
    let mut at = RUN;
    while at < LEAP - 0.2 {
        thud(&mut clip, at, 160.0, 0.3);
        thud(&mut clip, at + 0.09, 130.0, 0.25);
        at += 0.3;
    }
    for scroll in SCROLLS {
        let mut paper = Filter::default();
        clip.add(scroll, 0.7, |t| {
            0.3 * held(t, 0.7, 0.1, 0.3) * paper.around(noise(random), 2_600.0 + 1_800.0 * t, 1.2)
        });
    }
    // A little tune for the dance, one note to a hop and one between.
    const TUNE: [f32; 16] = [
        523.0, 659.0, 784.0, 880.0, 784.0, 659.0, 784.0, 1_047.0, 880.0, 784.0, 659.0, 587.0,
        659.0, 784.0, 880.0, 1_047.0,
    ];
    let mut at = SCROLLS[2] + 0.3;
    for pitch in TUNE {
        chime(&mut clip, at, pitch, 0.4, 0.22);
        at += BEAT / 2.0;
    }
    let mut clip = clip.in_hall(1.1, 0.25);
    baa(&mut clip, random, LEAP + 0.1, 1.1, 390.0, 1.8);
    baa(&mut clip, random, LAST_CALL, 0.7, 430.0, 1.6);
    baa(&mut clip, random, LAST_CALL + 0.8, 1.0, 380.0, 1.6);
    clip.finished()
}

/// It whistles on its way up.
fn rocket(clip: &mut Clip, random: &mut Rng, at: f32) {
    let (mut whistle, mut air) = (Wave::default(), Filter::default());
    clip.add(at, RISE, |t| {
        let way = t / RISE;
        let hiss = air.around(noise(random), 1_500.0 + 1_800.0 * way, 2.0);
        let whistle = whistle.sine(900.0 + 1_300.0 * way);
        held(t, RISE, 0.12, 0.25) * (0.16 * hiss + 0.05 * whistle) * (1.0 - 0.4 * fading(t, 0.2))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::{PEAK, RATE};

    #[test]
    fn it_is_as_long_as_it_shows_and_not_too_loud() {
        let samples = samples();
        let seconds = samples.len() as f32 / RATE;
        assert!(
            (LENGTH - 1.0..LENGTH + 1.0).contains(&seconds),
            "{seconds} s"
        );
        let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
        assert!((0.15..=PEAK + 0.001).contains(&peak), "{peak}");
        assert!(SHELLS.iter().all(|shell| shell.burst + 1.5 < LENGTH));
    }

    /// `SOUNDS=folder cargo test -p callio-client write_party -- --ignored`
    #[test]
    #[ignore = "writes a file"]
    fn write_party() {
        let folder = std::path::PathBuf::from(std::env::var_os("SOUNDS").unwrap());
        let bytes: Vec<_> = samples().iter().flat_map(|s| s.to_le_bytes()).collect();
        std::fs::write(folder.join("Party.f32"), bytes).unwrap();
    }
}
