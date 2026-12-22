//! Sound files (`.ogg`, `.wav`, `.mp3`, `.flac`) to AudioClips.
//!
//! Unity re-encodes clips to Vorbis with its own settings. We have no Vorbis encoder: an Ogg
//! file made by libvorbis (or anything using its setup headers, as nearly every encoder does)
//! has packets the player can use as they are, so those are stored without a second lossy
//! encoding. Anything else is decoded and stored as ADPCM (3.6 times smaller than PCM), or as
//! PCM when the importer asks for it.

mod setups;

use builder::audio::{Clip, LoadType, Sound, adpcm};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::yaml::{self, Node};

/// File extensions [`import`] reads.
pub const EXTENSIONS: [&str; 5] = ["ogg", "wav", "mp3", "flac", "oga"];

/// File ID of the AudioClip an audio importer makes.
pub const AUDIO_FILE_ID: i64 = 8_300_000;

/// The most a decoded clip keeps; higher rates are only for production files.
const MAX_RATE: u32 = 48000;

/// `AudioImporter` settings that change the clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImportSettings {
    pub load: LoadType,
    pub pcm: bool,
    pub mono: bool,
    pub preload: bool,
    /// `sampleRateOverride`, when the importer uses it.
    pub rate: Option<u32>,
}

impl Default for ImportSettings {
    fn default() -> Self {
        ImportSettings {
            load: LoadType::DecompressOnLoad,
            pcm: false,
            mono: false,
            preload: true,
            rate: None,
        }
    }
}

impl ImportSettings {
    /// Reads a `.meta` file's `AudioImporter` (defaults for anything missing).
    pub fn from_meta(meta: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(meta).map_err(|e| format!(".meta: {e}"))?;
        let root = yaml::parse_mapping(text).map_err(|e| format!(".meta: {e}"))?;
        let mut s = ImportSettings::default();
        let Some(ai) = root.get("AudioImporter") else {
            return Ok(s);
        };
        let int = |k: &str| {
            k.split('.')
                .try_fold(ai, |n, k| n.get(k))
                .and_then(Node::as_i64)
        };
        s.load = match int("defaultSettings.loadType") {
            Some(1) => LoadType::CompressedInMemory,
            Some(2) => LoadType::Streaming,
            _ => LoadType::DecompressOnLoad,
        };
        s.pcm = int("defaultSettings.compressionFormat") == Some(0);
        s.mono = int("forceToMono") == Some(1);
        if let Some(p) = int("defaultSettings.preloadAudioData").or_else(|| int("preloadAudioData"))
        {
            s.preload = p != 0;
        }
        if int("defaultSettings.sampleRateSetting") == Some(2) {
            s.rate = int("defaultSettings.sampleRateOverride")
                .and_then(|r| u32::try_from(r).ok())
                .filter(|r| (8000..=192_000).contains(r));
        }
        Ok(s)
    }
}

/// Reads a sound file (`ext`: its extension, a hint only).
pub fn import(bytes: &[u8], ext: &str, s: &ImportSettings) -> Result<Clip, String> {
    if !s.pcm
        && !s.mono
        && let Some(clip) = remux(bytes)
    {
        return Ok(clip);
    }
    let mut pcm = decode(bytes, ext)?;
    if s.mono && pcm.channels > 1 {
        pcm = pcm.to_mono();
    }
    let rate = s.rate.unwrap_or(MAX_RATE).min(pcm.rate);
    if rate < pcm.rate {
        pcm = pcm.resampled(rate);
    }
    let samples = pcm.samples.len() / pcm.channels;
    Ok(Clip {
        channels: pcm.channels as u32,
        rate: pcm.rate,
        samples: u32::try_from(samples).map_err(|_| "too long")?,
        sound: if s.pcm {
            Sound::Pcm(pcm.samples)
        } else {
            Sound::Adpcm(adpcm(&pcm.samples, pcm.channels))
        },
    })
}

/// The Vorbis packets of an Ogg file, if the player has its setup header.
fn remux(bytes: &[u8]) -> Option<Clip> {
    let (mut packets, samples) = ogg_packets(bytes)?;
    if packets.len() < 4 {
        return None;
    }
    let audio = packets.split_off(3);
    let id = &packets[0];
    if id.len() < 30 || !id.starts_with(b"\x01vorbis") {
        return None;
    }
    let channels = u32::from(id[11]);
    let rate = u32::from_le_bytes(id[12..16].try_into().ok()?);
    // Blocks of 256 and 2048 samples: what the player assumes.
    if id[28] != 0xb8 || !(1..=2).contains(&channels) {
        return None;
    }
    let setup = crc32(&packets[2]);
    setups::FMOD_SETUPS.binary_search(&setup).ok()?;
    let audio: Vec<Vec<u8>> = audio.into_iter().filter(|p| !p.is_empty()).collect();
    let decoded = *builder::audio::vorbis_positions(&audio).last()?;
    let samples = u32::try_from(samples).ok().filter(|&n| n > 0)?.min(decoded);
    Some(Clip {
        channels,
        rate,
        samples,
        sound: Sound::Vorbis {
            setup,
            packets: audio,
        },
    })
}

/// The packets of an Ogg file's first stream, and its last granule position.
fn ogg_packets(b: &[u8]) -> Option<(Vec<Vec<u8>>, u64)> {
    let mut packets = Vec::new();
    let mut cur = Vec::new();
    let mut serial = None;
    let mut end = 0;
    let mut at = 0;
    while let Some(head) = b.get(at..at + 27) {
        if !head.starts_with(b"OggS") {
            break;
        }
        let granule = u64::from_le_bytes(head[6..14].try_into().ok()?);
        let this = &head[14..18];
        let n = usize::from(head[26]);
        let sizes = b.get(at + 27..at + 27 + n)?;
        let mut p = at + 27 + n;
        let size: usize = sizes.iter().map(|&s| usize::from(s)).sum();
        // A file cut short keeps its whole pages.
        if b.len() < p + size {
            break;
        }
        at = p + size;
        if *serial.get_or_insert(this) != this {
            continue;
        }
        for &s in sizes {
            cur.extend_from_slice(&b[p..p + usize::from(s)]);
            p += usize::from(s);
            if s < 255 {
                packets.push(std::mem::take(&mut cur));
            }
        }
        // −1: no packet ends on the page.
        if granule != u64::MAX {
            end = granule;
        }
    }
    Some((packets, end))
}

fn crc32(b: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(b);
    c.sum()
}

/// Interleaved 16-bit samples.
struct Pcm {
    channels: usize,
    rate: u32,
    samples: Vec<i16>,
}

impl Pcm {
    fn to_mono(&self) -> Pcm {
        let mix = |f: &[i16]| {
            (f.iter().map(|&s| i32::from(s)).sum::<i32>() / self.channels as i32) as i16
        };
        Pcm {
            channels: 1,
            rate: self.rate,
            samples: self.samples.chunks_exact(self.channels).map(mix).collect(),
        }
    }

    /// Down to `rate`: each sample is the average of what it covers.
    fn resampled(&self, rate: u32) -> Pcm {
        let step = f64::from(self.rate) / f64::from(rate);
        let frames = self.samples.len() / self.channels;
        let mut samples = Vec::new();
        for i in 0..(frames as f64 / step) as usize {
            let (a, b) = (i as f64 * step, (i + 1) as f64 * step);
            for c in 0..self.channels {
                let mut sum = 0.0;
                for f in a as usize..(b.ceil() as usize).min(frames) {
                    let w = b.min(f as f64 + 1.0) - a.max(f as f64);
                    sum += w * f64::from(self.samples[f * self.channels + c]);
                }
                samples.push((sum / step).round() as i16);
            }
        }
        Pcm {
            channels: self.channels,
            rate,
            samples,
        }
    }
}

fn decode(bytes: &[u8], ext: &str) -> Result<Pcm, String> {
    let e = |e: Error| e.to_string();
    let source = std::io::Cursor::new(bytes.to_vec());
    let mut hint = Hint::new();
    hint.with_extension(ext);
    let mut format = symphonia::default::get_probe()
        .format(
            &hint,
            MediaSourceStream::new(Box::new(source), Default::default()),
            &FormatOptions {
                enable_gapless: true,
                ..Default::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(e)?
        .format;
    let track = format.default_track().ok_or("no sound in the file")?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(e)?;
    let mut out: Option<Pcm> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            // The end of the file is an unexpected end of input.
            Err(Error::IoError(_)) => break,
            Err(x) => return Err(e(x)),
        };
        if packet.track_id() != id {
            continue;
        }
        let part = match decoder.decode(&packet) {
            Ok(p) => p,
            // One bad packet is skipped, as players do.
            Err(Error::DecodeError(_)) => continue,
            Err(x) => return Err(e(x)),
        };
        let spec = *part.spec();
        let pcm = out.get_or_insert_with(|| Pcm {
            channels: spec.channels.count(),
            rate: spec.rate,
            samples: Vec::new(),
        });
        if pcm.channels != spec.channels.count() || pcm.rate != spec.rate {
            return Err("the format changes within the file".into());
        }
        let mut buf = SampleBuffer::<i16>::new(part.capacity() as u64, spec);
        buf.copy_interleaved_ref(part);
        pcm.samples.extend_from_slice(buf.samples());
    }
    let mut pcm = out
        .filter(|p| !p.samples.is_empty())
        .ok_or("no sound in the file")?;
    if pcm.channels > 2 {
        // Avatars play stereo at most; surround files are mixed down.
        pcm = pcm.to_mono();
    }
    Ok(pcm)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
        let data = samples.len() as u32 * 2;
        let mut w = b"RIFF".to_vec();
        w.extend_from_slice(&(36 + data).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0");
        w.extend_from_slice(&channels.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        w.extend_from_slice(&(channels * 2).to_le_bytes());
        w.extend_from_slice(b"\x10\0data");
        w.extend_from_slice(&data.to_le_bytes());
        samples
            .iter()
            .for_each(|s| w.extend_from_slice(&s.to_le_bytes()));
        w
    }

    #[test]
    fn wav_becomes_pcm_or_adpcm_by_its_import_settings() {
        let s: Vec<i16> = (0..2000).map(|i| (i * 7 % 3000) as i16).collect();
        let file = wav(44100, 2, &s);
        let meta = b"fileFormatVersion: 2\nAudioImporter:\n  defaultSettings:\n    loadType: 1\n    compressionFormat: 0\n  forceToMono: 0\n";
        let set = ImportSettings::from_meta(meta).unwrap();
        assert_eq!((set.load, set.pcm), (LoadType::CompressedInMemory, true));
        let c = import(&file, "wav", &set).unwrap();
        assert_eq!((c.channels, c.rate, c.samples), (2, 44100, 1000));
        assert_eq!(c.sound, Sound::Pcm(s));
        let c = import(&file, "wav", &ImportSettings::default()).unwrap();
        assert!(matches!(c.sound, Sound::Adpcm(b) if b.len() == 16 * 72));
    }

    #[test]
    fn mono_and_rate_settings_apply() {
        let file = wav(48000, 2, &[100, 300].repeat(4800));
        let set = ImportSettings {
            mono: true,
            pcm: true,
            rate: Some(24000),
            ..Default::default()
        };
        let c = import(&file, "wav", &set).unwrap();
        assert_eq!((c.channels, c.rate, c.samples), (1, 24000, 2400));
        assert_eq!(c.sound, Sound::Pcm(vec![200; 2400]));
    }

    #[test]
    fn not_a_sound_file_is_an_error() {
        assert!(import(b"hello", "ogg", &ImportSettings::default()).is_err());
        assert!(import(b"", "wav", &ImportSettings::default()).is_err());
    }

    #[test]
    fn setups_are_sorted_for_the_search() {
        assert!(setups::FMOD_SETUPS.is_sorted());
    }
}
