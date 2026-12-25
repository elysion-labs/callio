//! Plays through a real Windows device and records the result. Needs the VB-Audio
//! virtual cable: `cargo test -p callio-audio-device -- --ignored --nocapture`.
#![cfg(windows)]

use std::{
    f32::consts::TAU,
    thread::sleep,
    time::{Duration, Instant},
};

use callio_audio_device::{AudioBackend, DeviceInfo, OpenRequest, Route, WasapiBackend};

fn cable(devices: &[DeviceInfo], name: &str) -> Option<String> {
    let device = devices.iter().find(|device| device.name.starts_with(name));
    Some(device.expect("VB-Cable is not installed").id.clone())
}

#[test]
#[ignore = "needs the VB-Audio virtual cable"]
fn a_tone_survives_the_virtual_cable() {
    let devices = WasapiBackend.devices().unwrap();
    println!("{devices:#?}");
    let route = Route {
        input: cable(&devices.inputs, "CABLE Output"),
        output: cable(&devices.outputs, "CABLE Input"),
    };
    for stereo in [false, true] {
        let mut session = WasapiBackend.open(&OpenRequest {
            route: route.clone(),
            stereo,
            system_aec: !stereo,
        });
        let mut capture = session.capture.take().unwrap().unwrap();
        let mut playback = session.playback.take().unwrap().unwrap();
        println!(
            "stereo {stereo}: channels {}, system AEC {}",
            capture.channels, capture.system_aec
        );

        let mut recorded = Vec::new();
        let (mut position, mut heard) = (0_usize, None);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            // Keep 40 ms queued, as the client does.
            while playback.buffer().capacity() - playback.slots() < 3_840 {
                let sample = 0.3 * (TAU * 440.0 * position as f32 / 48_000.0).sin();
                playback.push_entire_slice(&[sample, sample]).unwrap();
                position += 1;
            }
            while let Ok(sample) = capture.samples.pop() {
                if sample.abs() > 0.05 && heard.is_none() {
                    heard = Some(start.elapsed());
                }
                recorded.push(sample);
            }
            sleep(Duration::from_millis(2));
        }
        assert!(!session.is_lost());
        println!("round trip through both devices: {:?}", heard.unwrap());

        let mono: Vec<f32> = recorded
            .chunks_exact(capture.channels)
            .map(|f| f[0])
            .collect();
        let seconds = mono.len() as f32 / 48_000.0;
        assert!((1.7..2.2).contains(&seconds), "{seconds} s recorded");
        let last = &mono[mono.len() - 24_000..];
        let project = |f: fn(f32) -> f32| -> f32 {
            let phase = |i: usize| TAU * 440.0 * i as f32 / 48_000.0;
            last.iter().enumerate().map(|(i, s)| s * f(phase(i))).sum()
        };
        let energy: f32 = last.iter().map(|s| s * s).sum();
        let tone = project(f32::sin).powi(2) + project(f32::cos).powi(2);
        let purity = 2.0 * tone / (last.len() as f32 * energy);
        println!("purity {purity}");
        assert!(purity > 0.95, "purity {purity}");
    }
}
