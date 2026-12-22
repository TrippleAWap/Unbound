//! AudioClips: the FSB5 sound bank Unity keeps in a bundle's `.resource` file (one sample per
//! bank, as Unity writes them) and the AudioClip object pointing at it.
//!
//! Layout checked against Unity's own banks (Vorbis, ADPCM and PCM): 60-byte header, sample
//! header, then the data, each part padded to 32 bytes. Vorbis packets are stored with a `u16`
//! size before each and no Ogg headers: the player has the setup headers and finds the one to
//! use by its CRC-32, so only streams made with a setup it knows can be stored
//! (`import::audio`).

use unity_assets::value::Value;
use unity_assets::write::default_value;

use crate::typetrees::TypeTrees;

/// Class ID of AudioClip.
pub const AUDIO_CLIP: i32 = 83;

/// Banks and the parts in them are padded to this.
pub const ALIGN: usize = 32;

/// Encoded sound data.
#[derive(Debug, Clone, PartialEq)]
pub enum Sound {
    /// Interleaved 16-bit samples.
    Pcm(Vec<i16>),
    /// 36-byte blocks of 64 samples per channel, interleaved by channel ([`adpcm`]).
    Adpcm(Vec<u8>),
    /// Vorbis audio packets.
    Vorbis {
        /// CRC-32 of the stream's setup header.
        setup: u32,
        packets: Vec<Vec<u8>>,
    },
}

/// One sound as a bank holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub channels: u32,
    pub rate: u32,
    /// Samples per channel.
    pub samples: u32,
    pub sound: Sound,
}

/// `AudioClip.loadType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadType {
    DecompressOnLoad = 0,
    CompressedInMemory = 1,
    Streaming = 2,
}

/// The rate's index in a sample header, for rates that have one.
fn rate_index(rate: u32) -> Option<u64> {
    const RATES: [u32; 11] = [
        4000, 8000, 11000, 11025, 16000, 22050, 24000, 32000, 44100, 48000, 96000,
    ];
    RATES.iter().position(|&r| r == rate).map(|i| i as u64)
}

/// Extra sample header data: (type, bytes).
fn chunk(kind: u32, data: &[u8], more: bool) -> Vec<u8> {
    let head = kind << 25 | (data.len() as u32) << 1 | u32::from(more);
    let mut out = head.to_le_bytes().to_vec();
    out.extend_from_slice(data);
    out
}

/// Whether a Vorbis packet has the long block (2048 samples; short ones have 256). Every setup
/// the player knows has two modes, short then long.
fn long_block(packet: &[u8]) -> bool {
    packet.first().is_some_and(|b| b & 2 != 0)
}

/// Samples a Vorbis stream decodes to after each packet.
pub fn vorbis_positions(packets: &[Vec<u8>]) -> Vec<u32> {
    let mut at = 0u32;
    let mut last = None;
    packets
        .iter()
        .map(|p| {
            let block = if long_block(p) { 2048u32 } else { 256 };
            if let Some(l) = last {
                at += (l + block) / 4;
            }
            last = Some(block);
            at
        })
        .collect()
}

/// The FSB5 bank holding `clip`.
pub fn bank(clip: &Clip) -> Result<Vec<u8>, String> {
    if clip.channels != 1 && clip.channels != 2 {
        return Err(format!("{} channels (only 1 or 2)", clip.channels));
    }
    // 30 bits in the sample header.
    if clip.samples >= 1 << 30 {
        return Err("too long".into());
    }
    let mut data = Vec::new();
    let mut chunks: Vec<(u32, Vec<u8>)> = Vec::new();
    if rate_index(clip.rate).is_none() {
        chunks.push((2, clip.rate.to_le_bytes().to_vec()));
    }
    let mut samples = clip.samples;
    let mode: u32 = match &clip.sound {
        Sound::Pcm(s) => {
            data.reserve(s.len() * 2);
            s.iter()
                .for_each(|v| data.extend_from_slice(&v.to_le_bytes()));
            2
        }
        Sound::Adpcm(b) => {
            data.extend_from_slice(b);
            samples = samples.next_multiple_of(64);
            7
        }
        Sound::Vorbis { setup, packets } => {
            // Per second, the last packet ending by then: where it ends and where it is stored.
            let mut seek = Vec::new();
            let mut second = clip.rate;
            let mut prev = None;
            for (p, end) in packets.iter().zip(vorbis_positions(packets)) {
                while end > second {
                    if let Some((e, o)) = prev {
                        let (e, o): (u32, u32) = (e, o);
                        seek.extend_from_slice(&e.to_le_bytes());
                        seek.extend_from_slice(&o.to_le_bytes());
                    }
                    second += clip.rate;
                }
                prev = Some((end, data.len() as u32));
                let n = u16::try_from(p.len()).map_err(|_| "Vorbis packet too large")?;
                data.extend_from_slice(&n.to_le_bytes());
                data.extend_from_slice(p);
            }
            let mut c = setup.to_le_bytes().to_vec();
            c.extend_from_slice(&(seek.len() as u32).to_le_bytes());
            c.extend_from_slice(&seek);
            chunks.push((11, c));
            // A zero size ends the packets.
            data.extend_from_slice(&[0, 0]);
            15
        }
    };
    data.resize(data.len().next_multiple_of(ALIGN), 0);

    let info = u64::from(!chunks.is_empty())
        | rate_index(clip.rate).unwrap_or(0) << 1
        | u64::from(clip.channels - 1) << 5
        | u64::from(samples) << 34;
    let mut head = info.to_le_bytes().to_vec();
    let n = chunks.len();
    for (i, (kind, d)) in chunks.iter().enumerate() {
        head.extend_from_slice(&chunk(*kind, d, i + 1 < n));
    }
    head.resize((60 + head.len()).next_multiple_of(ALIGN) - 60, 0);

    let mut out = b"FSB5".to_vec();
    for v in [1, 1, head.len() as u32, 0, data.len() as u32, mode] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    // Flags (Unity sets the first for Vorbis), then a hash nothing checks and padding.
    out.extend_from_slice(&u32::from(mode == 15).to_le_bytes());
    out.resize(60, 0);
    out.extend_from_slice(&head);
    out.extend_from_slice(&data);
    Ok(out)
}

/// The AudioClip object for `clip` (its `m_Resource` is filled in by the packer).
pub fn audio_clip(
    trees: &TypeTrees,
    name: &str,
    clip: &Clip,
    load: LoadType,
    preload: bool,
) -> Result<Value, String> {
    let tree = trees.class(AUDIO_CLIP).ok_or("no AudioClip type tree")?;
    let mut v = default_value(tree);
    let fields = [
        ("m_Name", Value::String(name.into())),
        ("m_LoadType", Value::Int(load as i64)),
        ("m_Channels", Value::Int(i64::from(clip.channels))),
        ("m_Frequency", Value::Int(i64::from(clip.rate))),
        ("m_BitsPerSample", Value::Int(16)),
        (
            "m_Length",
            Value::Float((f64::from(clip.samples) / f64::from(clip.rate)) as f32),
        ),
        ("m_PreloadAudioData", Value::Bool(preload)),
        // The SDK refuses avatars whose clips don't load in the background.
        ("m_LoadInBackground", Value::Bool(true)),
        ("m_Legacy3D", Value::Bool(true)),
        (
            "m_CompressionFormat",
            Value::Int(match clip.sound {
                Sound::Pcm(_) => 0,
                Sound::Vorbis { .. } => 1,
                Sound::Adpcm(_) => 2,
            }),
        ),
    ];
    for (k, x) in fields {
        v.set(k, x).map_err(|e| e.to_string())?;
    }
    Ok(v)
}

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

/// An IMA ADPCM channel: the predicted sample and step index.
#[derive(Clone, Copy, Default)]
struct Ima {
    sample: i32,
    index: i32,
}

impl Ima {
    fn step(&mut self, nibble: u8) {
        let step = STEPS[self.index as usize];
        let mut d = step >> 3;
        for (bit, s) in [(4, step), (2, step >> 1), (1, step >> 2)] {
            if nibble & bit != 0 {
                d += s;
            }
        }
        if nibble & 8 != 0 {
            d = -d;
        }
        self.sample = (self.sample + d).clamp(-32768, 32767);
        const MOVE: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
        self.index = (self.index + MOVE[usize::from(nibble & 7)]).clamp(0, 88);
    }

    /// The nibble that gets closest to `want`.
    fn encode(&mut self, want: i32) -> u8 {
        let step = STEPS[self.index as usize];
        let d = want - self.sample;
        let mut left = d.abs();
        let mut n = if d < 0 { 8 } else { 0 };
        for (bit, s) in [(4, step), (2, step >> 1), (1, step >> 2)] {
            if left >= s {
                n |= bit;
                left -= s;
            }
        }
        self.step(n);
        n
    }
}

/// Encodes interleaved samples as FMOD's ADPCM: per channel a block has its first sample and
/// step index, then 4-bit steps in groups of 8 per channel; the last step of a block is unused.
pub fn adpcm(samples: &[i16], channels: usize) -> Vec<u8> {
    const BLOCK: usize = 64;
    let frames = samples.len() / channels;
    let at =
        |f: usize, c: usize| i32::from(samples[f.min(frames.saturating_sub(1)) * channels + c]);
    let mut out = Vec::with_capacity(frames.div_ceil(BLOCK) * 36 * channels);
    if frames == 0 {
        return out;
    }
    let mut state = vec![Ima::default(); channels];
    for (c, s) in state.iter_mut().enumerate() {
        let d = (at(1, c) - at(0, c)).abs();
        s.index = STEPS.iter().position(|&x| x >= d).unwrap_or(88) as i32;
    }
    for start in (0..frames).step_by(BLOCK) {
        let mut nibbles = Vec::with_capacity(channels);
        for (c, s) in state.iter_mut().enumerate() {
            s.sample = at(start, c);
            out.extend_from_slice(&(s.sample as i16).to_le_bytes());
            out.extend_from_slice(&[s.index as u8, 0]);
            let mut n = [0u8; BLOCK];
            for (i, n) in n[..BLOCK - 1].iter_mut().enumerate() {
                *n = s.encode(at(start + 1 + i, c));
            }
            nibbles.push(n);
        }
        for group in 0..BLOCK / 8 {
            for n in &nibbles {
                let g = &n[group * 8..group * 8 + 8];
                out.extend(g.as_chunks::<2>().0.iter().map(|p| p[0] | p[1] << 4));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frames: usize, channels: usize) -> Vec<i16> {
        (0..frames * channels)
            .map(|i| ((i as f32 * 0.05).sin() * 12000.0) as i16)
            .collect()
    }

    fn decode(data: &[u8], channels: usize) -> Vec<i16> {
        let mut out = Vec::new();
        for block in data.chunks(36 * channels) {
            let mut frames = vec![vec![0i16; 64]; channels];
            for c in 0..channels {
                let h = &block[c * 4..c * 4 + 4];
                let mut s = Ima {
                    sample: i32::from(i16::from_le_bytes([h[0], h[1]])),
                    index: i32::from(h[2]),
                };
                for i in 0..64 {
                    frames[c][i] = s.sample as i16;
                    let byte = block[channels * 4 + (i / 8 * channels + c) * 4 + i % 8 / 2];
                    s.step(if i % 2 == 0 { byte & 15 } else { byte >> 4 });
                }
            }
            for i in 0..64 {
                out.extend(frames.iter().map(|f| f[i]));
            }
        }
        out
    }

    #[test]
    fn adpcm_decodes_close_to_the_samples() {
        for channels in [1, 2] {
            let s = tone(1000, channels);
            let back = decode(&adpcm(&s, channels), channels);
            assert_eq!(back.len(), 1024 * channels);
            let worst = s.iter().zip(&back).map(|(a, b)| (a - b).abs()).max();
            assert!(worst.unwrap() < 900, "{worst:?}");
        }
    }

    #[test]
    fn banks_are_laid_out_as_unity_writes_them() {
        let clip = |sound| Clip {
            channels: 2,
            rate: 44100,
            samples: 512333,
            sound,
        };
        // Sample headers of Unity's own banks: frequency 8, stereo, sample count.
        let b = bank(&clip(Sound::Pcm(vec![1; 10]))).unwrap();
        assert_eq!(b.len() % ALIGN, 0);
        assert_eq!(
            b[4..28],
            [
                1, 0, 0, 0, 1, 0, 0, 0, 36, 0, 0, 0, 0, 0, 0, 0, 32, 0, 0, 0, 2, 0, 0, 0
            ]
        );
        let info = u64::from_le_bytes(b[60..68].try_into().unwrap());
        assert_eq!((info & 63, info >> 34), (8 << 1 | 1 << 5, 512333));
        let b = bank(&clip(Sound::Adpcm(vec![0; 72]))).unwrap();
        let info = u64::from_le_bytes(b[60..68].try_into().unwrap());
        assert_eq!(info >> 34, 512384);
        // An unusual rate is spelled out.
        let mut c = clip(Sound::Pcm(vec![1; 10]));
        c.rate = 12345;
        let b = bank(&c).unwrap();
        assert_eq!(
            b[68..76],
            [
                &(2u32 << 25 | 4 << 1).to_le_bytes()[..],
                &12345u32.to_le_bytes()
            ]
            .concat()
        );
    }

    #[test]
    fn vorbis_seek_table_has_the_last_packet_of_each_second() {
        // Long packets of 10 bytes: 1024 samples each after the first.
        let packets = vec![vec![2u8; 10]; 100];
        assert_eq!(vorbis_positions(&packets)[..3], [0, 1024, 2048]);
        let b = bank(&Clip {
            channels: 1,
            rate: 44100,
            samples: 99 * 1024,
            sound: Sound::Vorbis { setup: 7, packets },
        })
        .unwrap();
        let word = |i: usize| u32::from_le_bytes(b[68 + i * 4..72 + i * 4].try_into().unwrap());
        assert_eq!(word(0) >> 25, 11);
        assert_eq!((word(1), word(2)), (7, 16));
        // 43 × 1024 = 44032 ≤ 44100, 86 × 1024 = 88064 ≤ 88200.
        assert_eq!((word(3), word(4)), (44032, 43 * 12));
        assert_eq!((word(5), word(6)), (88064, 86 * 12));
    }
}
