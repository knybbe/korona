//! Subtle procedural wood-clack, rail-thud, and pocket-drop WebAudio synthesis
//! via `macroquad::audio` (zero external audio assets, mute toggleable).

use crate::physics::StepAudio;
#[cfg(any(target_arch = "wasm32", feature = "native-audio"))]
use macroquad::audio::{load_sound_from_bytes, play_sound, PlaySoundParams};
use macroquad::audio::Sound;

const SAMPLE_RATE: u32 = 22_050;

pub struct AudioSystem {
    pub muted: bool,
    pub volume: f32,
    #[cfg(any(target_arch = "wasm32", feature = "native-audio"))]
    sounds: Option<LoadedSounds>,
    load_attempted: bool,
    clack_cooldown: f32,
    rail_cooldown: f32,
}

#[allow(dead_code)]
struct LoadedSounds {
    strike: Sound,
    clack: Sound,
    rail: Sound,
    pocket: Sound,
}

impl AudioSystem {
    pub fn new(muted: bool) -> Self {
        Self {
            muted,
            volume: 0.8,
            #[cfg(any(target_arch = "wasm32", feature = "native-audio"))]
            sounds: None,
            load_attempted: false,
            clack_cooldown: 0.0,
            rail_cooldown: 0.0,
        }
    }

    #[allow(dead_code)]
    pub fn set_volume(&mut self, vol01: f32) {
        self.volume = vol01.clamp(0.0, 1.0);
    }

    pub async fn ensure_loaded(&mut self) {
        if self.load_attempted {
            return;
        }
        self.load_attempted = true;
        #[cfg(any(target_arch = "wasm32", feature = "native-audio"))]
        {
            let strike_wav = synth_cue_strike();
            let clack_wav = synth_disc_clack();
            let rail_wav = synth_rail_thud();
            let pocket_wav = synth_pocket_drop();
            if let (Ok(strike), Ok(clack), Ok(rail), Ok(pocket)) = (
                load_sound_from_bytes(&strike_wav).await,
                load_sound_from_bytes(&clack_wav).await,
                load_sound_from_bytes(&rail_wav).await,
                load_sound_from_bytes(&pocket_wav).await,
            ) {
                self.sounds = Some(LoadedSounds {
                    strike,
                    clack,
                    rail,
                    pocket,
                });
            }
        }
    }

    pub fn tick(&mut self, dt: f32, step_audio: StepAudio) {
        self.clack_cooldown = (self.clack_cooldown - dt).max(0.0);
        self.rail_cooldown = (self.rail_cooldown - dt).max(0.0);

        if self.muted {
            return;
        }

        if step_audio.max_disc_impulse > 0.04 && self.clack_cooldown <= 0.0 {
            let vol = (step_audio.max_disc_impulse / 3.2).clamp(0.08, 0.58);
            self.play_ref(|s| &s.clack, vol);
            self.clack_cooldown = 0.018;
        }

        if step_audio.max_rail_speed > 0.08 && self.rail_cooldown <= 0.0 {
            let vol = (step_audio.max_rail_speed / 3.4).clamp(0.06, 0.50);
            self.play_ref(|s| &s.rail, vol);
            self.rail_cooldown = 0.026;
        }

        if step_audio.pocket_drops > 0 {
            self.play_ref(|s| &s.pocket, 0.52);
        }
    }

    pub fn play_cue_strike(&self, power01: f32) {
        if self.muted {
            return;
        }
        let vol = (0.16 + 0.42 * power01).clamp(0.14, 0.58);
        self.play_ref(|s| &s.strike, vol);
    }

    #[allow(unused_variables)]
    fn play_ref(&self, pick: impl FnOnce(&LoadedSounds) -> &Sound, volume: f32) {
        let scaled = (volume * self.volume).clamp(0.0, 1.0);
        if scaled <= 0.001 {
            return;
        }
        #[cfg(any(target_arch = "wasm32", feature = "native-audio"))]
        if let Some(ref bank) = self.sounds {
            play_sound(
                pick(bank),
                PlaySoundParams {
                    looped: false,
                    volume: scaled,
                },
            );
        }
    }
}

/// Encode mono 16-bit PCM samples (`22,050 Hz`) as a standard 44-byte RIFF/WAVE buffer.
pub fn encode_wav_i16(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let riff_len = 36 + data_len;
    let byte_rate = SAMPLE_RATE * 2;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // AudioFormat = 1 (PCM)
    out.extend_from_slice(&1u16.to_le_bytes()); // NumChannels = 1
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // BlockAlign = 2
    out.extend_from_slice(&16u16.to_le_bytes()); // BitsPerSample = 16
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[allow(dead_code)]
fn synth_cue_strike() -> Vec<u8> {
    let n = (SAMPLE_RATE as f32 * 0.048) as usize;
    let mut pcm = Vec::with_capacity(n);
    let mut noise = 0x1234_5678u32;
    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE as f32;
        noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let wn = ((noise >> 16) as i32 as f32 / 32768.0) - 1.0;
        let env = (-t * 95.0).exp();
        let click = (-t * 340.0).exp() * wn * 0.45;
        let wood = ((t * 1720.0 * std::f32::consts::TAU).sin() * 0.55
            + (t * 890.0 * std::f32::consts::TAU).sin() * 0.45)
            * env;
        let v = ((wood + click) * 0.85).clamp(-1.0, 1.0);
        pcm.push((v * 30000.0) as i16);
    }
    encode_wav_i16(&pcm)
}

#[allow(dead_code)]
fn synth_disc_clack() -> Vec<u8> {
    let n = (SAMPLE_RATE as f32 * 0.042) as usize;
    let mut pcm = Vec::with_capacity(n);
    let mut noise = 0x8765_4321u32;
    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE as f32;
        noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let wn = ((noise >> 16) as i32 as f32 / 32768.0) - 1.0;
        let attack = (t * 1800.0).min(1.0);
        let ring = ((t * 2380.0 * std::f32::consts::TAU).sin() * (-t * 115.0).exp() * 0.52)
            + ((t * 1410.0 * std::f32::consts::TAU).sin() * (-t * 90.0).exp() * 0.36)
            + ((t * 3240.0 * std::f32::consts::TAU).sin() * (-t * 170.0).exp() * 0.22);
        let transient = wn * (-t * 420.0).exp() * 0.35;
        let v = (attack * (ring + transient) * 0.90).clamp(-1.0, 1.0);
        pcm.push((v * 31000.0) as i16);
    }
    encode_wav_i16(&pcm)
}

#[allow(dead_code)]
fn synth_rail_thud() -> Vec<u8> {
    let n = (SAMPLE_RATE as f32 * 0.060) as usize;
    let mut pcm = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE as f32;
        let attack = (t * 1200.0).min(1.0);
        let body = (t * 390.0 * std::f32::consts::TAU).sin() * (-t * 68.0).exp() * 0.62
            + (t * 760.0 * std::f32::consts::TAU).sin() * (-t * 105.0).exp() * 0.38;
        let v = (attack * body * 0.85).clamp(-1.0, 1.0);
        pcm.push((v * 29000.0) as i16);
    }
    encode_wav_i16(&pcm)
}

#[allow(dead_code)]
fn synth_pocket_drop() -> Vec<u8> {
    let n = (SAMPLE_RATE as f32 * 0.135) as usize;
    let mut pcm = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / SAMPLE_RATE as f32;
        // Soft wooden rim tap at t = 0 followed by hollow pocket-box drop thud at t = 46 ms.
        let rim = (t * 1560.0 * std::f32::consts::TAU).sin() * (-t * 140.0).exp() * 0.35;
        let drop = if t >= 0.046 {
            let td = t - 0.046;
            ((td * 310.0 * std::f32::consts::TAU).sin() * (-td * 52.0).exp() * 0.62
                + (td * 640.0 * std::f32::consts::TAU).sin() * (-td * 85.0).exp() * 0.34)
                * (td * 900.0).min(1.0)
        } else {
            0.0
        };
        let v = ((rim + drop) * 0.88).clamp(-1.0, 1.0);
        pcm.push((v * 29000.0) as i16);
    }
    encode_wav_i16(&pcm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn riff_wav_header_is_valid() {
        let wav = encode_wav_i16(&[0, 1200, -1200, 0]);
        assert_eq!(wav.len(), 44 + 8);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 8);
    }
}
