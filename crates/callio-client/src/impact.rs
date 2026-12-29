//! The sounds of emoji that are thrown at someone. Each begins with the flight, so that
//! it hits when the picture does.

use fastrand::Rng;

use crate::{
    emoji::Emoji,
    synth::{Clip, Filter, Wave, between, fading, held, noise},
};

/// When it hits, in seconds.
const HIT: f32 = 0.65;
/// How long someone is in the bubble, in seconds.
const BURST: f32 = 1.5;

/// The whole sound in mono. Empty for an emoji that hits without one.
pub(crate) fn samples(emoji: Emoji) -> Vec<f32> {
    if !emoji.hits() {
        return Vec::new();
    }
    // Always the same sound.
    let random = &mut Rng::with_seed(u64::from(emoji.number()));
    let mut clip = Clip::default();
    match emoji {
        Emoji::Bomb => falling(&mut clip),
        Emoji::Lightning => {}
        _ => whoosh(&mut clip, random),
    }
    match emoji {
        Emoji::Clap => {
            for (at, loudness) in [(0.0, 0.8), (0.2, 0.9), (0.4, 1.0)] {
                clap(&mut clip, random, HIT + at, 1_250.0, loudness);
            }
        }
        Emoji::Bomb => {
            blast(&mut clip, random, HIT, 1.0, 0.45);
            clip = clip.in_hall(1.2, 0.3);
        }
        Emoji::Tomato => splat(&mut clip, random, 1_500.0, 1.0),
        Emoji::Egg => {
            for at in [0.0, 0.018, 0.05] {
                crack(&mut clip, random, HIT + at, 0.9);
            }
            splat(&mut clip, random, 2_200.0, 0.45);
        }
        Emoji::Poo => {
            bubble(&mut clip, HIT, 95.0, 1.0);
            splat(&mut clip, random, 700.0, 0.9);
            bubble(&mut clip, HIT + 0.24, 130.0, 0.5);
        }
        Emoji::Pie => {
            thud(&mut clip, HIT, 90.0, 0.8);
            splat(&mut clip, random, 900.0, 0.7);
        }
        Emoji::Splash => splash(&mut clip, random),
        Emoji::Slipper => {
            clap(&mut clip, random, HIT, 900.0, 1.0);
            thud(&mut clip, HIT, 150.0, 0.6);
        }
        Emoji::Hammer => {
            for (at, pitch) in [(0.0, 420.0), (0.22, 400.0), (0.44, 340.0)] {
                bonk(&mut clip, HIT + at, pitch);
            }
        }
        Emoji::Lightning => {
            crackle(&mut clip, random, HIT - 0.12, 0.45);
            blast(&mut clip, random, HIT + 0.04, 0.8, 0.7);
            clip = clip.in_hall(1.5, 0.35);
        }
        Emoji::Snow => {
            let mut air = Filter::default();
            clip.add(HIT, 0.3, |t| {
                air.below(noise(random), 1_900.0) * (t / 0.002).min(1.0) * fading(t, 0.045)
            });
            thud(&mut clip, HIT, 110.0, 0.35);
        }
        Emoji::Rose => {
            for (at, pitch) in [(0.0, 784.0), (0.1, 988.0), (0.2, 1_175.0), (0.3, 1_568.0)] {
                chime(&mut clip, HIT + at, pitch, 0.7, 0.35);
            }
            clip = clip.in_hall(0.9, 0.35);
        }
        Emoji::KissMark => smack(&mut clip, random),
        Emoji::Money => {
            chime(&mut clip, HIT, 1_975.0, 0.5, 0.12);
            chime(&mut clip, HIT + 0.09, 2_637.0, 1.0, 0.5);
            for _ in 0..12 {
                let at = HIT + 0.2 + between(random, 0.0, 0.8);
                chime(&mut clip, at, between(random, 3_000.0, 5_200.0), 0.25, 0.05);
            }
        }
        Emoji::Firecracker => {
            let mut at = HIT;
            for bang in 0..13_u8 {
                let loudness = if bang == 12 {
                    1.0
                } else {
                    between(random, 0.5, 0.8)
                };
                blast(&mut clip, random, at, loudness, 0.05);
                at += between(random, 0.05, 0.1);
            }
            clip = clip.in_hall(0.6, 0.25);
        }
        Emoji::Sheep => {
            thud(&mut clip, HIT, 95.0, 1.0);
            bonk(&mut clip, HIT, 300.0);
            baa(&mut clip, random, HIT + 0.22, 0.85, 400.0, 1.3);
        }
        Emoji::CatPaw => {
            for at in [0.0, 0.22, 0.44] {
                thud(&mut clip, HIT + at, 210.0, 0.6);
                bubble(&mut clip, HIT + at + 0.02, 520.0, 0.35);
            }
            meow(&mut clip, HIT + 0.62, 1.1);
        }
        Emoji::Fish => {
            for (at, loudness) in [(0.0, 1.0), (0.2, 0.8), (0.4, 0.9), (0.6, 1.0)] {
                clap(&mut clip, random, HIT + at, 780.0, loudness);
                bubble(&mut clip, HIT + at + 0.01, 180.0, 0.5);
            }
        }
        Emoji::Duck => {
            for (at, loudness) in [(0.0, 1.0), (0.42, 0.8), (0.74, 0.6)] {
                squeak(&mut clip, HIT + at, loudness);
            }
        }
        Emoji::Bubble => {
            bubble(&mut clip, HIT, 260.0, 0.8);
            bubble(&mut clip, HIT + 0.12, 390.0, 0.5);
            crack(&mut clip, random, HIT + BURST, 0.7);
            bubble(&mut clip, HIT + BURST, 900.0, 0.9);
        }
        Emoji::Corgi => {
            for (at, pitch) in [(0.0, 190.0), (0.26, 220.0)] {
                boing(&mut clip, HIT + at, pitch);
            }
            bark(&mut clip, random, HIT + 0.55, 1.2);
            bark(&mut clip, random, HIT + 0.8, 1.2);
        }
        _ => {}
    }
    clip.finished()
}

/// Two hands that fly at each other and meet.
pub(crate) fn high_five() -> Vec<f32> {
    let random = &mut Rng::with_seed(5);
    let mut clip = Clip::default();
    whoosh(&mut clip, random);
    clap(&mut clip, random, HIT, 1_000.0, 1.0);
    clap(&mut clip, random, HIT + 0.004, 1_500.0, 0.8);
    for (at, pitch) in [
        (0.05, 1_047.0),
        (0.12, 1_319.0),
        (0.19, 1_568.0),
        (0.26, 2_093.0),
    ] {
        chime(&mut clip, HIT + at, pitch, 0.22, 0.3);
    }
    clip.in_hall(0.8, 0.35).finished()
}

/// Something passes through the air.
fn whoosh(clip: &mut Clip, random: &mut Rng) {
    let mut air = Filter::default();
    clip.add(0.0, HIT, |t| {
        let way = t / HIT;
        let pitch = 450.0 + 1_100.0 * (way * std::f32::consts::PI).sin();
        0.22 * way * held(t, HIT, 0.1, 0.04) * air.around(noise(random), pitch, 1.6)
    });
}

/// The whistle of a falling bomb.
fn falling(clip: &mut Clip) {
    let mut whistle = Wave::default();
    clip.add(0.0, HIT, |t| {
        let way = t / HIT;
        0.16 * held(t, HIT, 0.05, 0.02) * whistle.sine(1_700.0 - 1_050.0 * way * way)
    });
}

pub(crate) fn blast(clip: &mut Clip, random: &mut Rng, at: f32, loudness: f32, time: f32) {
    let (mut fire, mut ground) = (Filter::default(), Wave::default());
    clip.add(at, 4.0 * time, |t| {
        let pitch = 140.0 + 3_800.0 * fading(t, 0.25 * time);
        let fire = fire.below(noise(random), pitch) * fading(t, 0.6 * time);
        let ground = ground.sine(42.0 + 90.0 * fading(t, 0.05)) * fading(t, 0.7 * time);
        loudness * (t / 0.0008).min(1.0) * (1.5 * fire + 0.8 * ground)
    });
}

/// Something soft and wet bursts. `pitch` is higher for thinner things.
fn splat(clip: &mut Clip, random: &mut Rng, pitch: f32, loudness: f32) {
    for (at, share) in [(0.0, 1.0), (0.055, 0.5), (0.12, 0.3)] {
        let (mut body, mut wet) = (Filter::default(), Filter::default());
        clip.add(HIT + at, 0.3, |t| {
            let noise = noise(random);
            let body = body.below(noise, pitch * (0.3 + 0.9 * fading(t, 0.03)));
            let wet = wet.around(noise, pitch * (0.7 + 6.0 * t), 5.0);
            let shape = (t / 0.0015).min(1.0);
            loudness * share * shape * (body * fading(t, 0.04) + 0.9 * wet * fading(t, 0.06))
        });
    }
}

fn splash(clip: &mut Clip, random: &mut Rng) {
    let (mut water, mut spray) = (Filter::default(), Filter::default());
    clip.add(HIT, 0.9, |t| {
        let noise = noise(random);
        let water = water.below(noise, 500.0 + 2_600.0 * fading(t, 0.12)) * fading(t, 0.16);
        let spray = spray.above(noise, 3_500.0) * fading((t - 0.05).abs(), 0.1);
        (t / 0.004).min(1.0) * (water + 0.25 * spray)
    });
    for _ in 0..11 {
        let at = HIT + 0.12 + between(random, 0.0, 0.7);
        bubble(clip, at, between(random, 420.0, 1_100.0), 0.22);
    }
}

/// A drop or a bubble, whose pitch rises.
fn bubble(clip: &mut Clip, at: f32, pitch: f32, loudness: f32) {
    let mut wave = Wave::default();
    clip.add(at, 0.12, |t| {
        loudness * (t / 0.003).min(1.0) * fading(t, 0.03) * wave.sine(pitch * (1.0 + 9.0 * t))
    });
}

fn crack(clip: &mut Clip, random: &mut Rng, at: f32, loudness: f32) {
    let mut shell = Filter::default();
    clip.add(at, 0.04, |t| {
        loudness * shell.around(noise(random), 3_300.0, 1.4) * 2.0 * fading(t, 0.005)
    });
}

fn clap(clip: &mut Clip, random: &mut Rng, at: f32, pitch: f32, loudness: f32) {
    let (mut palm, mut air) = (Filter::default(), Filter::default());
    clip.add(at, 0.14, |t| {
        let noise = noise(random);
        let snap = palm.around(noise, pitch, 1.5) * fading(t, 0.013);
        let body = air.around(noise, pitch * 0.5, 1.0) * fading(t, 0.028);
        loudness * (t / 0.0006).min(1.0) * (2.2 * snap + 0.8 * body)
    });
}

pub(crate) fn thud(clip: &mut Clip, at: f32, pitch: f32, loudness: f32) {
    let mut wave = Wave::default();
    clip.add(at, 0.3, |t| {
        let pitch = pitch * (0.7 + 0.8 * fading(t, 0.02));
        loudness * (t / 0.001).min(1.0) * fading(t, 0.06) * wave.sine(pitch)
    });
}

/// A hollow head.
fn bonk(clip: &mut Clip, at: f32, pitch: f32) {
    let mut waves = [(); 3].map(|()| Wave::default());
    clip.add(at, 0.3, |t| {
        let parts = [(1.0, 1.0, 0.07), (2.42, 0.5, 0.03), (4.1, 0.3, 0.012)];
        let ring = waves
            .iter_mut()
            .zip(parts)
            .map(|(wave, (times, share, time))| {
                share * fading(t, time) * wave.sine(pitch * times * (1.0 + 0.25 * fading(t, 0.01)))
            });
        (t / 0.0008).min(1.0) * ring.sum::<f32>()
    });
}

pub(crate) fn crackle(clip: &mut Clip, random: &mut Rng, at: f32, length: f32) {
    for _ in 0..34 {
        let at = at + between(random, 0.0, length);
        let loudness = between(random, 0.3, 1.0);
        let mut spark = Filter::default();
        clip.add(at, 0.02, |t| {
            loudness * spark.above(noise(random), 2_400.0) * fading(t, 0.003)
        });
    }
}

pub(crate) fn chime(clip: &mut Clip, at: f32, pitch: f32, loudness: f32, time: f32) {
    let (mut ring, mut top) = (Wave::default(), Wave::default());
    clip.add(at, 5.0 * time, |t| {
        let ring = ring.sine(pitch) * fading(t, time);
        let top = top.sine(pitch * 2.76) * fading(t, 0.3 * time);
        loudness * (t / 0.002).min(1.0) * (ring + 0.3 * top)
    });
}

/// A sheep. `pitch` is lower for larger ones.
pub(crate) fn baa(
    clip: &mut Clip,
    random: &mut Rng,
    at: f32,
    length: f32,
    pitch: f32,
    loudness: f32,
) {
    let mut throat = Wave::default();
    let mut mouth = [(); 3].map(|()| Filter::default());
    let mut lips = Filter::default();
    clip.add(at, length, |t| {
        let share = t / length;
        // The lips open, and then the voice bleats.
        let open = (t / 0.13).min(1.0);
        let bleat = (std::f32::consts::TAU * 8.5 * t).sin() * open;
        let pitch = pitch * (1.0 + 0.1 * (3.0 * share).min(1.0) - 0.2 * share + 0.045 * bleat);
        let reed = (2.0 * throat.saw(pitch)).tanh() + 0.07 * noise(random);
        let voice = 1.2 * mouth[0].around(reed, 500.0 + 330.0 * open, 4.0)
            + 1.0 * mouth[1].around(reed, 1_300.0 + 500.0 * open, 6.0)
            + 0.5 * mouth[2].around(reed, 2_700.0, 6.0);
        let shut = lips.below(reed, 420.0);
        let voice = open * voice + 0.7 * (1.0 - open) * shut;
        loudness * voice * (1.0 + 0.45 * bleat) * held(t, length, 0.03, 0.22)
    });
}

fn meow(clip: &mut Clip, at: f32, loudness: f32) {
    const LENGTH: f32 = 0.55;
    let mut throat = Wave::default();
    let mut mouth = [(); 2].map(|()| Filter::default());
    clip.add(at, LENGTH, |t| {
        let share = t / LENGTH;
        let open = (std::f32::consts::PI * share.powf(0.8)).sin();
        let reed = (1.6 * throat.saw(560.0 + 330.0 * open - 90.0 * share)).tanh();
        let voice = mouth[0].around(reed, 700.0 + 700.0 * open, 3.0)
            + 0.7 * mouth[1].around(reed, 2_500.0 - 700.0 * share, 5.0);
        loudness * voice * held(t, LENGTH, 0.06, 0.18)
    });
}

fn bark(clip: &mut Clip, random: &mut Rng, at: f32, loudness: f32) {
    let mut throat = Wave::default();
    let mut mouth = [(); 2].map(|()| Filter::default());
    clip.add(at, 0.17, |t| {
        let reed = (3.0 * throat.saw(300.0 + 420.0 * fading(t, 0.05))).tanh();
        let reed = reed + 0.35 * noise(random);
        let voice = mouth[0].around(reed, 850.0, 2.5) + 0.7 * mouth[1].around(reed, 1_700.0, 4.0);
        loudness * voice * held(t, 0.17, 0.008, 0.09)
    });
}

/// A rubber toy is pressed and lets go.
fn squeak(clip: &mut Clip, at: f32, loudness: f32) {
    for (at, length, from, to) in [
        (at, 0.13, 900.0, 1_500.0),
        (at + 0.16, 0.07, 1_250.0, 820.0),
    ] {
        let (mut reed, mut rubber) = (Wave::default(), Filter::default());
        clip.add(at, length, |t| {
            let reed = reed.square(from + (to - from) * t / length);
            loudness * rubber.around(reed, 1_900.0, 1.5) * held(t, length, 0.008, 0.03)
        });
    }
}

/// Something soft and round bounces off.
fn boing(clip: &mut Clip, at: f32, pitch: f32) {
    let mut wave = Wave::default();
    clip.add(at, 0.32, |t| {
        let wobble = (std::f32::consts::TAU * 17.0 * t).sin() * fading(t, 0.12);
        let pitch = pitch * (1.0 + 1.3 * t + 0.22 * wobble);
        (t / 0.002).min(1.0) * fading(t, 0.1) * wave.sine(pitch)
    });
}

/// Lips draw in air and let go.
fn smack(clip: &mut Clip, random: &mut Rng) {
    let (mut air, mut lips) = (Filter::default(), Wave::default());
    clip.add(HIT - 0.02, 0.15, |t| {
        let pitch = 1_300.0 + 9_000.0 * t;
        let shape = held(t, 0.15, 0.1, 0.012);
        shape * (1.4 * air.around(noise(random), pitch, 7.0) + 0.25 * lips.sine(pitch * 0.5))
    });
    bubble(clip, HIT + 0.13, 900.0, 0.8);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::{PEAK, RATE};

    fn power(part: &[f32]) -> f32 {
        (part.iter().map(|s| s * s).sum::<f32>() / part.len().max(1) as f32).sqrt()
    }

    #[test]
    fn what_hits_is_heard_when_it_is_seen_to_hit() {
        assert!((HIT - Emoji::FLIGHT.as_secs_f32()).abs() < f32::EPSILON);
        let thrown = Emoji::ALL.into_iter().filter(|emoji| emoji.hits());
        let sounds = thrown.map(|emoji| (format!("{emoji:?}"), samples(emoji)));
        for (name, samples) in sounds.chain([("high five".to_owned(), high_five())]) {
            let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
            assert!((0.15..=PEAK + 0.001).contains(&peak), "{name}: {peak}");
            let seconds = samples.len() as f32 / RATE;
            assert!((0.75..5.0).contains(&seconds), "{name}: {seconds} s");
            assert!(samples[0].abs() < 0.001, "{name} starts silent");
            assert!(samples.last().unwrap().abs() < 0.001, "{name} ends silent");
            let (flight, hit) = samples.split_at(((HIT - 0.13) * RATE) as usize);
            let loudest = hit.chunks(2_400).map(power).fold(0.0, f32::max);
            assert!((0.05..=0.21).contains(&loudest), "{name}: {loudest}");
            assert!(power(flight) < 0.5 * loudest, "{name} is quieter before");
        }
        assert!(samples(Emoji::Joy).is_empty());
    }

    /// `SOUNDS=folder cargo test -p callio-client write_impacts -- --ignored`
    #[test]
    #[ignore = "writes files"]
    fn write_impacts() {
        let folder = std::path::PathBuf::from(std::env::var_os("SOUNDS").unwrap());
        let thrown = Emoji::ALL.into_iter().filter(|emoji| emoji.hits());
        let sounds = thrown.map(|emoji| (format!("{emoji:?}"), samples(emoji)));
        for (name, samples) in sounds.chain([("HighFive".to_owned(), high_five())]) {
            let bytes: Vec<_> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            std::fs::write(folder.join(format!("{name}.f32")), bytes).unwrap();
        }
    }
}
