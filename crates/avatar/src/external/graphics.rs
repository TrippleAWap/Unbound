//! What tools need a graphics card and a texture importer for, asked for in JSON (`GraphicsCard`
//! in `dotnet/UnityShim` asks).

use std::collections::BTreeMap;

use import::pack_source::ShaderDirs;
use import::texture::{self, Image};
use renderer::gpu::SamplerKey;
use renderer::scene::blit::{Blitter, Painting, Picture, Texels};
use serde::Deserialize;
use shader_compiler::unity::Environment;
use unity_assets::texture::{TextureFormat, decode_texture};

use super::rig::Rig;

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Command {
    /// A texture to draw with; its texels follow.
    Show {
        id: u32,
        width: u32,
        height: u32,
        texels: Kind,
        mipmaps: bool,
        sampling: Sampling,
    },
    /// An empty canvas.
    Stretch {
        id: u32,
        width: u32,
        height: u32,
        texels: Kind,
        sampling: Sampling,
        fill: [f32; 4],
    },
    Paint(Paint),
    Read {
        id: u32,
    },
    Forget {
        id: u32,
    },
    /// RGBA pixels, which follow, in a format graphics cards read.
    Encode {
        width: u32,
        height: u32,
        format: i32,
        mipmaps: usize,
        srgb: bool,
    },
    /// The opposite.
    Decode {
        width: u32,
        height: u32,
        format: i32,
    },
    /// The image file that follows.
    Open,
    /// An avatar for a hierarchy.
    Rig(Rig),
    /// The format of an imported asset.
    Format {
        guid: String,
    },
    /// Its texels.
    Levels {
        guid: String,
    },
}

#[derive(Deserialize)]
pub struct Paint {
    id: u32,
    shader: String,
    pass: Option<usize>,
    keywords: Vec<String>,
    floats: BTreeMap<String, f32>,
    vectors: BTreeMap<String, [f32; 4]>,
    matrices: BTreeMap<String, [f32; 16]>,
    textures: BTreeMap<String, u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Srgb,
    Linear,
    Half,
}

#[derive(Deserialize)]
pub struct Sampling {
    filter: u32,
    wrap: [i32; 2],
    aniso: i32,
}

impl From<Kind> for Texels {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Srgb => Texels::Rgba8 { srgb: true },
            Kind::Linear => Texels::Rgba8 { srgb: false },
            Kind::Half => Texels::RgbaHalf,
        }
    }
}

impl From<Sampling> for SamplerKey {
    fn from(s: Sampling) -> Self {
        SamplerKey::from_import(s.filter, s.wrap, s.aniso)
    }
}

impl From<Paint> for Painting {
    fn from(p: Paint) -> Self {
        let rows = |m: [f32; 16]| std::array::from_fn(|r| std::array::from_fn(|c| m[r * 4 + c]));
        Painting {
            shader: p.shader,
            pass: p.pass,
            keywords: p.keywords,
            floats: p.floats.into_iter().collect(),
            vectors: p.vectors.into_iter().collect(),
            matrices: p.matrices.into_iter().map(|(n, m)| (n, rows(m))).collect(),
            textures: p.textures,
        }
    }
}

/// Splits a message into its command and the bytes after it.
pub fn read(message: &[u8]) -> Result<(Command, &[u8]), String> {
    let (length, rest) = message.split_first_chunk().ok_or("no command")?;
    let (json, bytes) = rest
        .split_at_checked(u32::from_le_bytes(*length) as usize)
        .ok_or("the command is cut off")?;
    let command = serde_json::from_slice(json).map_err(|e| format!("command: {e}"))?;
    Ok((command, bytes))
}

/// A graphics card, once a tool draws.
pub struct Card {
    shaders: ShaderDirs,
    blitter: Option<Blitter>,
}

impl Card {
    pub fn new(shaders: ShaderDirs) -> Self {
        Card {
            shaders,
            blitter: None,
        }
    }

    fn blitter(&mut self) -> Result<&mut Blitter, String> {
        if self.blitter.is_none() {
            let env = Environment {
                cg_includes: self.shaders.cg_includes.clone(),
                project_root: Some(self.shaders.project_root.clone()),
                linear: true,
            };
            let cache = (self.shaders.cache_dir.clone())
                .unwrap_or_else(|| std::env::temp_dir().join("unbound-tool-shaders"));
            self.blitter = Some(Blitter::new(env, cache, self.shaders.library.clone())?);
        }
        Ok(self.blitter.as_mut().expect("made above"))
    }

    /// Does everything that needs nothing of the avatar.
    pub fn run(&mut self, command: Command, bytes: &[u8]) -> Result<Vec<u8>, String> {
        match command {
            Command::Show {
                id,
                width,
                height,
                texels,
                mipmaps,
                sampling,
            } => {
                let picture = Picture {
                    size: (width, height),
                    texels: texels.into(),
                    data: bytes.to_vec(),
                    mipmaps,
                    sampler: sampling.into(),
                };
                self.blitter()?.show(id, picture)?;
            }
            Command::Stretch {
                id,
                width,
                height,
                texels,
                sampling,
                fill,
            } => {
                let size = (width, height);
                (self.blitter()?).stretch(id, size, texels.into(), sampling.into(), fill)?;
            }
            Command::Paint(paint) => self.blitter()?.paint(paint.id, &paint.into())?,
            Command::Read { id } => return self.blitter()?.read(id),
            Command::Forget { id } => self.blitter()?.forget(id),
            Command::Encode {
                width,
                height,
                format,
                mipmaps,
                srgb,
            } => {
                let picture = Image {
                    width,
                    height,
                    rgba: bytes.to_vec(),
                };
                if picture.rgba.len() != width as usize * height as usize * 4 {
                    return Err("the pixels are cut off".into());
                }
                let levels = match mipmaps {
                    0 | 1 => vec![picture],
                    _ => texture::mip_chain(picture, srgb),
                };
                let encoded = levels.iter().take(mipmaps.max(1));
                let encoded: Result<Vec<_>, _> =
                    encoded.map(|l| texture::encode(l, format)).collect();
                return Ok(encoded?.concat());
            }
            Command::Decode {
                width,
                height,
                format,
            } => {
                let picture = decode_texture(TextureFormat(format), width, height, bytes, None);
                return Ok(picture.map_err(|e| e.to_string())?.rgba);
            }
            Command::Open => {
                let picture = texture::rows_flipped(texture::decode(bytes)?);
                let size = [picture.width, picture.height].map(u32::to_le_bytes);
                return Ok([size.as_flattened(), &picture.rgba].concat());
            }
            Command::Rig(rig) => return rig.build().map(String::into_bytes),
            Command::Format { .. } | Command::Levels { .. } => {
                return Err("no asset to look at".into());
            }
        }
        Ok(Vec::new())
    }
}
