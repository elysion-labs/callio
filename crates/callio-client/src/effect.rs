//! Sound effects that people play to each other. Every client makes them itself, so
//! that they cost no traffic and no noise suppression spoils them.

use std::f32::consts::TAU;

use callio_voice::SAMPLE_RATE;
use fastrand::Rng;

const RATE: f32 = SAMPLE_RATE as f32;
/// How loud the loudest 50 ms of every effect are.
const LOUDNESS: f32 = 0.2;
const PEAK: f32 = 0.8;

/// A sound effect.
///
/// Clients send its position in [`ALL`](Self::ALL), so new ones go to the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Effect {
    /// A small audience claps.
    Applause,
    /// A snare drum rolls up to a crash.
    DrumRoll,
    /// What a drummer plays after a bad joke.
    Rimshot,
    /// A big gong.
    Gong,
    /// Trumpets announce a winner.
    Fanfare,
    /// A trombone regrets that it did not work.
    SadTrombone,
    /// Three blasts of an air horn.
    AirHorn,
    /// Three dark chords.
    Suspense,
    /// The answer is right.
    Correct,
    /// The answer is wrong.
    Wrong,
    /// Coins fall into a purse.
    Coins,
    /// Three shots from space.
    Laser,
    /// A spring lets go.
    Spring,
    /// A duck has something to say.
    Duck,
    /// Somebody could not hold it.
    Fart,
    /// Crickets in the silence after a remark.
    Crickets,
}

impl Effect {
    /// Every effect.
    pub const ALL: [Self; 16] = [
        Self::Applause,
        Self::DrumRoll,
        Self::Rimshot,
        Self::Gong,
        Self::Fanfare,
        Self::SadTrombone,
        Self::AirHorn,
        Self::Suspense,
        Self::Correct,
        Self::Wrong,
        Self::Coins,
        Self::Laser,
        Self::Spring,
        Self::Duck,
        Self::Fart,
        Self::Crickets,
    ];

    pub(crate) fn number(self) -> u8 {
        self as u8
    }

    pub(crate) fn numbered(number: u8) -> Option<Self> {
        Self::ALL.get(usize::from(number)).copied()
    }

    /// The whole sound in mono at [`SAMPLE_RATE`].
    pub(crate) fn samples(self) -> Vec<f32> {
        // Always the same sound.
        let mut random = Rng::with_seed(u64::from(self.number()) + 1);
        let clip = match self {
            Self::Applause => applause(&mut random),
            Self::DrumRoll => drum_roll(&mut random),
            Self::Rimshot => rimshot(&mut random),
            Self::Gong => gong(),
            Self::Fanfare => fanfare(),
            Self::SadTrombone => sad_trombone(),
            Self::AirHorn => air_horn(),
            Self::Suspense => suspense(&mut random),
            Self::Correct => correct(),
            Self::Wrong => wrong(),
            Self::Coins => coins(),
            Self::Laser => laser(),
            Self::Spring => spring(),
            Self::Duck => duck(&mut random),
            Self::Fart => fart(&mut random),
            Self::Crickets => crickets(),
        };
        clip.finished()
    }
}

/// A sound in the making. Times are in seconds.
#[derive(Default)]
struct Clip(Vec<f32>);

impl Clip {
    /// Adds what `sound` gives for each moment since `start`.
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "positions stay under a few seconds"
    )]
    fn add(&mut self, start: f32, length: f32, mut sound: impl FnMut(f32) -> f32) {
        let start = (start.max(0.0) * RATE) as usize;
        let length = (length * RATE) as usize;
        if self.0.len() < start + length {
            self.0.resize(start + length, 0.0);
        }
        for (at, sample) in self.0[start..start + length].iter_mut().enumerate() {
            // What still rings at the end must not click.
            let end = ((length - at) as f32 / (0.008 * RATE)).min(1.0);
            *sample += end * sound(at as f32 / RATE);
        }
    }

    /// Puts it into a small hall whose echo takes `seconds` to fade.
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "delays are short"
    )]
    fn in_hall(mut self, seconds: f32, share: f32) -> Self {
        let dry = self.0.len();
        self.0.resize(dry + (seconds * 0.7 * RATE) as usize, 0.0);
        let mut echo = vec![0.0; self.0.len()];
        for delay in [1_423_usize, 1_777, 1_949, 2_237] {
            let feedback = 0.001_f32.powf(delay as f32 / RATE / seconds);
            let mut line = vec![0.0; delay];
            let mut dull = 0.0;
            for (at, (sample, echo)) in self.0.iter().zip(&mut echo).enumerate() {
                let out = line[at % delay];
                dull += 0.6 * (out - dull);
                line[at % delay] = sample + feedback * dull;
                *echo += out / 4.0;
            }
        }
        for delay in [241_usize, 577] {
            let mut line = vec![0.0; delay];
            for (at, sample) in echo.iter_mut().enumerate() {
                let old = line[at % delay];
                let new = *sample + 0.6 * old;
                line[at % delay] = new;
                *sample = old - 0.6 * new;
            }
        }
        for (sample, echo) in self.0.iter_mut().zip(echo) {
            *sample += share * echo;
        }
        self
    }

    /// As loud as the others, without a click at the ends.
    #[expect(clippy::cast_precision_loss, reason = "clips are short")]
    fn finished(self) -> Vec<f32> {
        let mut samples = self.0;
        let power = |part: &[f32]| part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32;
        let loudest = samples
            .chunks(SAMPLE_RATE as usize / 20)
            .map(power)
            .fold(0.0, f32::max)
            .sqrt();
        let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
        let gain = (LOUDNESS / loudest).min(PEAK / peak);
        let length = samples.len();
        for (at, sample) in samples.iter_mut().enumerate() {
            let begin = at as f32 / (0.001 * RATE);
            let end = (length - 1 - at) as f32 / (0.03 * RATE);
            *sample *= gain * begin.min(end).min(1.0);
        }
        samples
    }
}

/// A repeating wave whose pitch may change on the way.
#[derive(Default)]
struct Wave(f32);

impl Wave {
    /// The next phase, from 0 to 1.
    fn step(&mut self, pitch: f32) -> f32 {
        let phase = self.0;
        self.0 = (phase + pitch / RATE).fract();
        phase
    }

    fn sine(&mut self, pitch: f32) -> f32 {
        (self.step(pitch) * TAU).sin()
    }

    /// Bright, like strings and reeds.
    fn saw(&mut self, pitch: f32) -> f32 {
        let step = pitch / RATE;
        let phase = self.step(pitch);
        2.0 * phase - 1.0 - smooth_jump(phase, step)
    }

    /// Hollow, like old games.
    fn square(&mut self, pitch: f32) -> f32 {
        let step = pitch / RATE;
        let phase = self.step(pitch);
        let wave = if phase < 0.5 { 1.0 } else { -1.0 };
        wave + smooth_jump(phase, step) - smooth_jump((phase + 0.5).fract(), step)
    }
}

/// Rounds the jump of a wave, which would else ring at wrong pitches.
fn smooth_jump(phase: f32, step: f32) -> f32 {
    if phase < step {
        let t = phase / step;
        t + t - t * t - 1.0
    } else if phase > 1.0 - step {
        let t = (phase - 1.0) / step;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

/// Splits a sound at a pitch.
#[derive(Default)]
struct Filter {
    low: f32,
    band: f32,
}

impl Filter {
    /// What is below, around and above `pitch`. `focus` narrows it.
    fn split(&mut self, input: f32, pitch: f32, focus: f32) -> (f32, f32, f32) {
        let g = (std::f32::consts::PI * pitch.min(0.45 * RATE) / RATE).tan();
        let k = 1.0 / focus;
        let high = (input - self.low - (g + k) * self.band) / (1.0 + g * (g + k));
        let band = self.band + g * high;
        let low = self.low + g * band;
        self.band = band + g * high;
        self.low = low + g * band;
        (low, k * band, high)
    }

    fn below(&mut self, input: f32, pitch: f32) -> f32 {
        self.split(input, pitch, 0.7).0
    }

    fn around(&mut self, input: f32, pitch: f32, focus: f32) -> f32 {
        self.split(input, pitch, focus).1
    }

    fn above(&mut self, input: f32, pitch: f32) -> f32 {
        self.split(input, pitch, 0.7).2
    }
}

fn noise(random: &mut Rng) -> f32 {
    random.f32() * 2.0 - 1.0
}

fn between(random: &mut Rng, low: f32, high: f32) -> f32 {
    low + (high - low) * random.f32()
}

/// Comes in over `attack` and goes out over the last `release` of `length`.
fn held(t: f32, length: f32, attack: f32, release: f32) -> f32 {
    (t / attack).min((length - t) / release).clamp(0.0, 1.0)
}

fn fading(t: f32, time: f32) -> f32 {
    (-t / time).exp()
}

fn applause(random: &mut Rng) -> Clip {
    const LENGTH: f32 = 3.2;
    let mut clip = Clip::default();
    for _ in 0..22 {
        // Everybody has their own hands, place and pace.
        let pitch = between(random, 750.0, 2_100.0);
        let focus = between(random, 1.0, 2.6);
        let near = between(random, 0.25, 1.0);
        let pace = between(random, 0.17, 0.27);
        let stops = between(random, LENGTH - 1.3, LENGTH);
        let mut at = between(random, 0.0, 0.45);
        while at < stops {
            let loudness = near * between(random, 0.7, 1.0) * ((stops - at) / 0.8).min(1.0);
            let pitch = pitch * between(random, 0.92, 1.08);
            let (mut palm, mut air) = (Filter::default(), Filter::default());
            clip.add(at, 0.09, |t| {
                let noise = noise(random);
                let snap = palm.around(noise, pitch, focus) * fading(t, 0.011);
                let body = air.around(noise, pitch * 0.55, 1.0) * fading(t, 0.02);
                loudness * (t / 0.0008).min(1.0) * (2.0 * snap + 0.6 * body)
            });
            at += pace * between(random, 0.88, 1.12);
        }
    }
    clip.in_hall(0.7, 0.5)
}

fn snare(clip: &mut Clip, random: &mut Rng, at: f32, loudness: f32) {
    let (mut head, mut ring) = (Wave::default(), Wave::default());
    let mut wires = Filter::default();
    clip.add(at, 0.26, |t| {
        let head = head.sine(185.0 + 90.0 * fading(t, 0.012)) * fading(t, 0.05);
        let ring = ring.sine(331.0) * fading(t, 0.03);
        let wires = wires.above(noise(random), 1_700.0) * fading(t, 0.055);
        loudness * (t / 0.0008).min(1.0) * (0.7 * head + 0.35 * ring + 0.75 * wires)
    });
}

fn kick(clip: &mut Clip, at: f32, loudness: f32) {
    let mut head = Wave::default();
    clip.add(at, 0.35, |t| {
        loudness * (t / 0.001).min(1.0) * head.sine(52.0 + 130.0 * fading(t, 0.03)) * fading(t, 0.1)
    });
}

fn tom(clip: &mut Clip, at: f32, pitch: f32) {
    let mut head = Wave::default();
    clip.add(at, 0.4, |t| {
        let pitch = pitch * (1.0 + 0.5 * fading(t, 0.03));
        (t / 0.001).min(1.0) * head.sine(pitch) * fading(t, 0.11)
    });
}

/// A cymbal that rings for about `time`.
fn crash(clip: &mut Clip, random: &mut Rng, at: f32, loudness: f32, time: f32) {
    // No two pitches of beaten metal fit together.
    let pitches = [411.0, 587.0, 743.0, 1_013.0, 1_327.0, 1_721.0];
    let mut waves = pitches.map(|pitch| (pitch * 2.7, Wave::default()));
    let (mut metal, mut air) = (Filter::default(), Filter::default());
    clip.add(at, time * 4.0, |t| {
        let sum = waves.iter_mut().map(|(pitch, wave)| wave.square(*pitch));
        let ring = metal.above(sum.sum::<f32>() / 6.0, 5_000.0) * fading(t, time);
        let hiss = air.above(noise(random), 3_800.0);
        let hiss = hiss * (0.6 * fading(t, time * 0.25) + 0.4 * fading(t, time));
        loudness * (t / 0.001).min(1.0) * (0.5 * ring + 0.7 * hiss)
    });
}

fn drum_roll(random: &mut Rng) -> Clip {
    const ROLL: f32 = 1.7;
    let mut clip = Clip::default();
    let (mut at, mut right) = (0.0, true);
    while at < ROLL {
        let growth = 0.18 + 0.62 * (at / ROLL).powi(2);
        let accent = if right { 1.0 } else { 0.78 };
        let loudness = growth * accent * between(random, 0.85, 1.0);
        snare(&mut clip, random, at, loudness);
        at += 0.045 * between(random, 0.93, 1.07);
        right = !right;
    }
    let end = ROLL + 0.09;
    snare(&mut clip, random, end, 1.2);
    kick(&mut clip, end, 1.0);
    crash(&mut clip, random, end, 0.8, 0.45);
    clip.in_hall(0.6, 0.25)
}

fn rimshot(random: &mut Rng) -> Clip {
    let mut clip = Clip::default();
    snare(&mut clip, random, 0.0, 0.9);
    tom(&mut clip, 0.17, 125.0);
    kick(&mut clip, 0.5, 1.0);
    snare(&mut clip, random, 0.5, 0.5);
    crash(&mut clip, random, 0.5, 0.75, 0.28);
    clip.in_hall(0.4, 0.2)
}

fn gong() -> Clip {
    const LENGTH: f32 = 3.8;
    // Pitch, loudness, how long it rings, and how long it takes to come up.
    let parts = [
        (1.0, 1.0, 1.7, 0.01),
        (1.51, 0.6, 1.4, 0.02),
        (2.03, 0.7, 1.2, 0.04),
        (2.62, 0.5, 1.0, 0.09),
        (3.31, 0.45, 0.8, 0.14),
        (4.17, 0.4, 0.7, 0.2),
        (5.39, 0.35, 0.6, 0.24),
        (6.83, 0.3, 0.5, 0.28),
        (8.71, 0.22, 0.4, 0.3),
        (11.3, 0.15, 0.3, 0.3),
    ];
    let mut clip = Clip::default();
    for (ratio, loudness, time, swell) in parts {
        // Two pitches close together make it shimmer.
        let (mut first, mut second) = (Wave::default(), Wave::default());
        clip.add(0.0, LENGTH, |t| {
            let pitch = 98.0 * ratio * (1.0 + 0.012 * fading(t, 0.3));
            let shimmer = 0.6 * first.sine(pitch) + 0.4 * second.sine(pitch * 1.004 + 0.7);
            loudness * shimmer * (t / swell).min(1.0) * fading(t, time)
        });
    }
    let mut beat = Wave::default();
    clip.add(0.0, 0.2, |t| {
        0.8 * (t / 0.002).min(1.0) * beat.sine(70.0) * fading(t, 0.05)
    });
    clip.in_hall(1.2, 0.3)
}

/// A brass instrument. `pitch` and `open`, from 0 to 1, follow the time.
fn brass(
    clip: &mut Clip,
    (at, length, loudness): (f32, f32, f32),
    pitch: impl Fn(f32) -> f32,
    open: impl Fn(f32) -> f32,
) {
    let (mut wave, mut lips) = (Wave::default(), Wave::default());
    let (mut bell, mut tube) = (Filter::default(), Filter::default());
    clip.add(at, length, |t| {
        // The lips take a moment to find the pitch.
        let pitch = pitch(t) * (1.0 - 0.03 * fading(t, 0.018));
        let force = held(t, length, 0.025, 0.05);
        let tone = 0.75 * wave.saw(pitch) + 0.25 * lips.saw(pitch * 1.003);
        let bright = pitch * (1.2 + 7.0 * open(t) * force);
        let tone = bell.split(tone, bright, 1.3).0;
        let tone = tone + 0.35 * tube.around(tone, 1_250.0, 1.5);
        loudness * force * tone
    });
}

fn fanfare() -> Clip {
    let mut clip = Clip::default();
    let mut play = |at: f32, length: f32, chord: [f32; 3]| {
        for (voice, note) in chord.into_iter().enumerate() {
            let loudness = [1.0, 0.7, 0.6][voice];
            let vibrato = move |t: f32| {
                let depth = 0.006 * ((t - 0.25) / 0.3).clamp(0.0, 1.0);
                note * (1.0 + depth * (t * 5.6 * TAU).sin())
            };
            brass(&mut clip, (at, length, loudness), vibrato, |_| 0.75);
        }
    };
    let (low, high) = ([392.0, 329.63, 261.63], [523.25, 392.0, 329.63]);
    play(0.0, 0.11, low);
    play(0.14, 0.11, low);
    play(0.28, 0.11, low);
    play(0.42, 0.3, high);
    play(0.76, 0.16, [466.16, 349.23, 293.66]);
    play(0.95, 1.15, [587.33, 440.0, 369.99].map(|p| p * 1.122_46));
    clip.in_hall(0.9, 0.35)
}

fn sad_trombone() -> Clip {
    let mut clip = Clip::default();
    // A hand before the bell makes the "wah".
    let wah = |t: f32| 0.12 + 0.5 * (t / 0.13).min(1.0) * fading((t - 0.13).max(0.0), 0.25);
    for (at, note) in [(0.0, 293.66), (0.38, 277.18), (0.76, 261.63)] {
        brass(&mut clip, (at, 0.33, 1.0), |_| note, wah);
    }
    let slide = |t: f32| {
        let shake = 0.022 * (t / 0.5).min(1.0) * (t * 5.2 * TAU).sin();
        246.94 * (1.0 + shake - 0.05 * (t / 1.35).powi(3))
    };
    let shaking = |t: f32| 0.28 + 0.16 * (t * 5.2 * TAU).sin() - 0.12 * t;
    brass(&mut clip, (1.14, 1.35, 1.05), slide, shaking);
    clip.in_hall(0.5, 0.25)
}

fn air_horn() -> Clip {
    let mut clip = Clip::default();
    for (at, length) in [(0.0, 0.14), (0.19, 0.14), (0.38, 1.0)] {
        let mut horns = [466.16, 554.37, 698.46].map(|pitch| (pitch, Wave::default()));
        let mut far = Filter::default();
        clip.add(at, length, |t| {
            let falls = 1.0 - 0.08 * fading((length - t).max(0.0), 0.06) - 0.05 * fading(t, 0.02);
            let sum = horns
                .iter_mut()
                .map(|(pitch, wave)| wave.saw(*pitch * falls));
            let loud = (2.2 * sum.sum::<f32>() / 3.0).tanh();
            far.split(loud, 3_400.0, 0.9).0 * held(t, length, 0.012, 0.06)
        });
    }
    clip.in_hall(0.8, 0.3)
}

fn suspense(random: &mut Rng) -> Clip {
    let mut clip = Clip::default();
    let chords = [
        (0.0, 0.32, [130.81, 155.56, 196.0]),
        (0.42, 0.32, [130.81, 155.56, 196.0]),
        (0.84, 1.9, [123.47, 174.61, 207.65]),
    ];
    for (at, length, chord) in chords {
        let last = length > 1.0;
        let notes = [chord[0] / 2.0, chord[0], chord[1], chord[2], chord[2] * 2.0];
        for note in notes {
            let (mut left, mut right) = (Wave::default(), Wave(0.4));
            let mut dark = Filter::default();
            clip.add(at, length, |t| {
                let tone = left.saw(note * 0.997) + right.saw(note * 1.003);
                let shake = if last {
                    0.8 + 0.2 * (t * 7.0 * TAU).sin()
                } else {
                    1.0
                };
                let bright = 500.0 + 1_900.0 * fading(t, 0.25);
                let fade = fading(t, if last { 1.0 } else { 0.4 });
                0.4 * shake * dark.below(tone, bright) * held(t, length, 0.01, 0.08) * fade
            });
        }
        kick(&mut clip, at, 2.2);
        let mut rumble = Filter::default();
        clip.add(at, 0.3, |t| {
            3.0 * rumble.below(noise(random), 160.0) * fading(t, 0.08)
        });
    }
    clip.in_hall(1.4, 0.45)
}

fn bell(clip: &mut Clip, at: f32, pitch: f32, time: f32) {
    let parts = [
        (1.0, 1.0, 1.0),
        (2.0, 0.3, 0.7),
        (2.76, 0.25, 0.4),
        (5.4, 0.12, 0.2),
    ];
    for (ratio, loudness, share) in parts {
        let mut wave = Wave::default();
        clip.add(at, time * 4.0, |t| {
            (t / 0.002).min(1.0) * loudness * wave.sine(pitch * ratio) * fading(t, time * share)
        });
    }
}

fn correct() -> Clip {
    let mut clip = Clip::default();
    for (at, pitch) in [(0.0, 783.99), (0.13, 1_046.5), (0.26, 1_318.5)] {
        bell(&mut clip, at, pitch, 0.22);
    }
    clip.in_hall(0.5, 0.2)
}

fn wrong() -> Clip {
    let mut clip = Clip::default();
    for (at, length) in [(0.0, 0.16), (0.23, 0.55)] {
        let (mut first, mut second) = (Wave::default(), Wave::default());
        let mut boxed = Filter::default();
        clip.add(at, length, |t| {
            let buzz = first.square(146.8) + second.saw(155.6);
            boxed.split(buzz, 1_600.0, 1.0).0 * held(t, length, 0.006, 0.03)
        });
    }
    clip
}

fn coins() -> Clip {
    let mut clip = Clip::default();
    let falls = [
        (0.0, 2_093.0),
        (0.07, 2_637.0),
        (0.16, 2_349.0),
        (0.22, 3_136.0),
        (0.33, 2_794.0),
        (0.42, 3_520.0),
    ];
    for (at, pitch) in falls {
        // Thin metal: the high parts are as strong as the low one.
        for (ratio, loudness, time) in [(1.0, 1.0, 0.12), (1.71, 0.7, 0.08), (2.93, 0.5, 0.05)] {
            let mut wave = Wave::default();
            clip.add(at, 0.6, |t| {
                (t / 0.0006).min(1.0) * loudness * wave.sine(pitch * ratio) * fading(t, time)
            });
        }
    }
    clip.in_hall(0.4, 0.15)
}

fn laser() -> Clip {
    let mut clip = Clip::default();
    for at in [0.0, 0.19, 0.38] {
        let mut wave = Wave::default();
        let mut soft = Filter::default();
        clip.add(at, 0.3, |t| {
            let pitch = 170.0 + 2_900.0 * fading(t, 0.055);
            let shot = soft.below(wave.square(pitch), 5_000.0);
            (t / 0.001).min(1.0) * shot * fading(t, 0.08)
        });
    }
    clip.in_hall(0.5, 0.25)
}

fn spring() -> Clip {
    let mut clip = Clip::default();
    let (mut wire, mut over, mut third) = (Wave::default(), Wave::default(), Wave::default());
    clip.add(0.0, 1.3, |t| {
        // It swings ever faster and less far.
        let swing = (TAU * (9.0 * t + 5.0 * t * t)).sin() * fading(t, 0.45);
        let pitch = 210.0 * (1.0 + 0.5 * t) * (1.0 + 0.38 * swing);
        let tone =
            wire.sine(pitch) + 0.5 * over.sine(pitch * 2.0) + 0.35 * third.sine(pitch * 3.01);
        (t / 0.003).min(1.0) * tone * fading(t, 0.38)
    });
    clip.in_hall(0.3, 0.15)
}

fn duck(random: &mut Rng) -> Clip {
    let mut clip = Clip::default();
    for (at, length) in [(0.0, 0.17), (0.25, 0.15), (0.45, 0.26)] {
        let mut reed = Wave::default();
        let mut mouth = [Filter::default(), Filter::default(), Filter::default()];
        let mut rough = 0.0;
        clip.add(at, length, |t| {
            let share = t / length;
            rough += 0.02 * (noise(random) - rough);
            let pitch = 235.0 * (1.0 + 0.16 * (share * 3.1).sin() - 0.22 * share + 1.2 * rough);
            let reed = (3.0 * reed.saw(pitch)).tanh() + 0.12 * noise(random);
            let wide = (share * 3.1).sin();
            let voice = 1.4 * mouth[0].around(reed, 750.0 + 450.0 * wide, 5.0)
                + 1.1 * mouth[1].around(reed, 1_750.0 + 250.0 * wide, 7.0)
                + 0.5 * mouth[2].around(reed, 2_900.0, 6.0);
            voice * held(t, length, 0.012, 0.05)
        });
    }
    clip.in_hall(0.3, 0.12)
}

fn fart(random: &mut Rng) -> Clip {
    const LENGTH: f32 = 1.15;
    let mut clip = Clip::default();
    let mut phase = 0.0_f32;
    let mut pulse = 1.0;
    let mut wander = 0.0;
    let (mut body, mut flesh) = (Filter::default(), Filter::default());
    clip.add(0.0, LENGTH, |t| {
        let share = t / LENGTH;
        wander += 0.0012 * (noise(random) - wander);
        let pitch = 118.0 - 45.0 * share + 18.0 * (share * 11.0).sin() + 700.0 * wander;
        phase += pitch.max(35.0) / RATE;
        if phase >= 1.0 {
            phase -= 1.0;
            // No flap is like the last one, and less so near the end.
            pulse = between(random, 1.0 - 0.75 * share, 1.0);
        }
        let flap = pulse * (fading(phase, 0.13) - 0.13) * (phase / 0.02).min(1.0);
        let flap = flap * (1.0 + 0.5 * noise(random));
        let sound = body.split(flap, 850.0, 1.6).0 + 0.8 * flesh.around(flap, 330.0, 1.5);
        sound * held(t, LENGTH, 0.015, 0.22)
    });
    clip
}

fn crickets() -> Clip {
    let mut clip = Clip::default();
    for (first, pitch, loudness) in [(0.0, 4_350.0, 1.0), (0.31, 4_720.0, 0.45)] {
        for chirp in 0..5_u8 {
            for pulse in 0..4_u8 {
                let mut wing = Wave::default();
                let at = first + 0.62 * f32::from(chirp) + 0.034 * f32::from(pulse);
                let grows = loudness * (0.55 + 0.15 * f32::from(pulse));
                clip.add(at, 0.024, |t| {
                    let shape = (t / 0.024 * std::f32::consts::PI).sin();
                    grows * shape * shape * wing.sine(pitch * (1.0 - 0.6 * t))
                });
            }
        }
    }
    clip.in_hall(0.9, 0.25)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_are_short_and_equally_loud_and_do_not_click() {
        for effect in Effect::ALL {
            let samples = effect.samples();
            let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
            assert!((0.2..=PEAK + 0.001).contains(&peak), "{effect:?}: {peak}");
            let seconds = samples.len() as f32 / RATE;
            assert!((0.5..5.0).contains(&seconds), "{effect:?}: {seconds} s");
            assert!(samples[0].abs() < 0.001, "{effect:?} starts silent");
            assert!(
                samples.last().unwrap().abs() < 0.001,
                "{effect:?} ends silent"
            );
            let loudest = samples
                .chunks(SAMPLE_RATE as usize / 20)
                .map(|part| (part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32).sqrt())
                .fold(0.0, f32::max);
            assert!((0.08..=0.21).contains(&loudest), "{effect:?}: {loudest}");
        }
    }

    #[test]
    fn numbers_name_the_same_effect_everywhere() {
        for effect in Effect::ALL {
            assert_eq!(Effect::numbered(effect.number()), Some(effect));
        }
        assert_eq!(Effect::numbered(200), None);
    }

    /// Writes them as raw 32-bit floats to listen to:
    /// `EFFECTS=folder cargo test -p callio-client write_effects -- --ignored`
    #[test]
    #[ignore = "writes files"]
    fn write_effects() {
        let folder = std::path::PathBuf::from(std::env::var_os("EFFECTS").unwrap());
        for effect in Effect::ALL {
            let bytes: Vec<_> = effect
                .samples()
                .iter()
                .flat_map(|s| s.to_le_bytes())
                .collect();
            std::fs::write(folder.join(format!("{effect:?}.f32")), bytes).unwrap();
        }
    }
}
