//! What the user chose, kept between runs.

use std::collections::HashMap;

use callio_client::{
    AecMode, AudioSelection, MusicQuality, Quality, Sounds, Suppressor, Talk, VoiceSettings,
};
use nsh_core::storage::Storage;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::platform::TalkKey;

const PREFERENCES: &str = "preferences";
const PEOPLE: &str = "people";

/// Who removes the echo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Echo {
    #[default]
    System,
    Software,
    Off,
}

/// What takes the noise out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Denoise {
    Steady,
    #[default]
    Light,
    Deep,
}

/// How good what the user plays to the room sounds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ShareQuality {
    Saving,
    #[default]
    High,
    Best,
}

/// When the microphone is sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum TalkMode {
    #[default]
    Voice,
    Push,
    Always,
}

/// Volumes are in percent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub(crate) input: Option<String>,
    pub(crate) output: Option<String>,
    pub(crate) input_volume: u8,
    pub(crate) output_volume: u8,
    /// Closing the window keeps the app beside the clock. Only desktops can choose.
    pub(crate) tray: bool,
    /// Then shows the people in the room in a small window. Only desktops can choose.
    pub(crate) mini_window: bool,
    pub(crate) music: bool,
    pub(crate) echo: Echo,
    /// Off keeps the choice below for later.
    pub(crate) noise_suppression: bool,
    pub(crate) denoise: Denoise,
    pub(crate) automatic_gain: bool,
    /// Turns down shrill sounds.
    pub(crate) soften: bool,
    pub(crate) limiter: bool,
    /// Short sounds for what the user does.
    pub(crate) own_sounds: bool,
    /// Short sounds for others entering and leaving the room.
    pub(crate) member_sounds: bool,
    /// Tells the user when they speak while muted.
    pub(crate) mute_reminder: bool,
    /// The volume of the effects that people play, in percent.
    pub(crate) effect_volume: u8,
    /// The volume of what others play to the room, in percent.
    pub(crate) listen_volume: u8,
    /// How loud the others get what the user plays, in percent.
    pub(crate) share_volume: u8,
    pub(crate) share_quality: ShareQuality,
    /// The phone moves when something is pressed or happens.
    pub(crate) haptics: bool,
    pub(crate) talk: TalkMode,
    /// How easily speech is noticed, in percent.
    pub(crate) sensitivity: u8,
    pub(crate) key: TalkKey,
    /// Writes a log on this device.
    pub(crate) log: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            input: None,
            output: None,
            input_volume: 100,
            output_volume: 100,
            tray: true,
            mini_window: true,
            music: false,
            echo: Echo::default(),
            noise_suppression: true,
            denoise: Denoise::default(),
            automatic_gain: true,
            soften: true,
            limiter: true,
            own_sounds: true,
            member_sounds: true,
            mute_reminder: true,
            effect_volume: 70,
            listen_volume: 70,
            share_volume: 100,
            share_quality: ShareQuality::default(),
            haptics: true,
            talk: TalkMode::default(),
            sensitivity: 50,
            key: TalkKey::default(),
            log: true,
        }
    }
}

impl Preferences {
    pub(crate) fn load() -> Self {
        load(PREFERENCES)
    }

    pub(crate) fn save(&self) {
        save(PREFERENCES, self);
    }

    pub(crate) fn audio(&self) -> AudioSelection {
        AudioSelection {
            input: self.input.clone(),
            output: self.output.clone(),
        }
    }

    /// The speech probability from which the microphone is sent.
    pub(crate) fn threshold(&self) -> f32 {
        (1.0 - f32::from(self.sensitivity) / 100.0).clamp(0.05, 0.95)
    }

    pub(crate) fn voice(&self) -> VoiceSettings {
        VoiceSettings {
            quality: if self.music {
                Quality::HighFidelity
            } else {
                Quality::Voice
            },
            aec: match self.echo {
                Echo::System => AecMode::System,
                Echo::Software => AecMode::Software,
                Echo::Off => AecMode::Off,
            },
            noise_suppression: self.noise_suppression.then_some(match self.denoise {
                Denoise::Steady => Suppressor::Steady,
                Denoise::Light => Suppressor::Light,
                Denoise::Deep => Suppressor::Deep,
            }),
            automatic_gain: self.automatic_gain,
            soften: self.soften,
            limiter: self.limiter,
            talk: match self.talk {
                TalkMode::Voice => Talk::Voice(self.threshold()),
                TalkMode::Push => Talk::Push,
                TalkMode::Always => Talk::Always,
            },
            input_volume: f32::from(self.input_volume) / 100.0,
            output_volume: f32::from(self.output_volume) / 100.0,
            sounds: Sounds {
                own: self.own_sounds,
                members: self.member_sounds,
                effects: f32::from(self.effect_volume) / 100.0,
            },
            mute_reminder: self.mute_reminder,
            music_volume: f32::from(self.listen_volume) / 100.0,
            share_volume: f32::from(self.share_volume) / 100.0,
            share_quality: match self.share_quality {
                ShareQuality::Saving => MusicQuality::Saving,
                ShareQuality::High => MusicQuality::High,
                ShareQuality::Best => MusicQuality::Best,
            },
        }
    }
}

/// How this user wants to hear someone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Hearing {
    /// In percent.
    pub(crate) volume: u8,
    pub(crate) silenced: bool,
}

impl Default for Hearing {
    fn default() -> Self {
        Self {
            volume: 100,
            silenced: false,
        }
    }
}

impl Hearing {
    pub(crate) fn effective(self) -> f32 {
        if self.silenced {
            0.0
        } else {
            f32::from(self.volume) / 100.0
        }
    }
}

/// How to hear people, by account.
pub(crate) type People = HashMap<u32, Hearing>;

pub(crate) fn load_people() -> People {
    load(PEOPLE)
}

pub(crate) fn save_people(people: &People) {
    save(PEOPLE, people);
}

fn load<T: Default + DeserializeOwned>(key: &str) -> T {
    let saved = Storage::get_item(key).map(|text| serde_json::from_str(&text));
    match saved {
        Some(Ok(value)) => value,
        Some(Err(error)) => {
            tracing::warn!("{key} does not load, using the defaults: {error}");
            T::default()
        }
        None => T::default(),
    }
}

fn save<T: Serialize>(key: &str, value: &T) {
    match serde_json::to_string(value) {
        // Losing it costs only choosing it again.
        Ok(text) => drop(Storage::set_item(key, text.as_str())),
        Err(error) => tracing::error!("{key} cannot be saved: {error}"),
    }
}
