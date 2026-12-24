//! Draws textures into textures with a material, the way Unity's `Graphics.Blit` does: what
//! texture tools (atlas packers, bakers) need of a graphics card.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use builder::shader::PassVariant;
use builder::shader_library::ShaderLibrary;
use import::avatar::MaterialAsset;
use import::texture::{Image, ImportSettings, mip_chain};
use shader_compiler::unity::Environment;

use super::super::layout::{PassState, TexInfo, layout_pass};
use super::super::{collector_quad, fullscreen_values};
use super::*;
use crate::assets::Encoded;
use crate::math::Mat4;
use crate::shaders::{ShaderCompiler, ShaderSource, passes};
use crate::uniforms::{MaterialValues, Val, fill};

/// `Hidden/BlitCopy`, in our own words.
const COPY_SHADER: &str = r#"Shader "Hidden/UnboundCopy" {
    Properties { _MainTex ("Texture", 2D) = "" {} }
    SubShader { Pass {
        ZTest Always Cull Off ZWrite Off
        CGPROGRAM
        #pragma vertex vert
        #pragma fragment frag
        #include "UnityCG.cginc"
        sampler2D _MainTex;
        float4 _MainTex_ST;
        struct Corner { float4 vertex : POSITION; float2 uv : TEXCOORD0; };
        Corner vert(Corner v) {
            v.vertex = UnityObjectToClipPos(v.vertex);
            v.uv = TRANSFORM_TEX(v.uv, _MainTex);
            return v;
        }
        float4 frag(Corner i) : SV_Target { return tex2D(_MainTex, i.uv); }
        ENDCG
    } }
}"#;

/// How texels are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Texels {
    /// Four bytes, decoded to linear when sampled if `srgb`.
    Rgba8 { srgb: bool },
    /// Four half floats.
    RgbaHalf,
}

impl Texels {
    fn format(self) -> DXGI_FORMAT {
        match self {
            Texels::Rgba8 { srgb: true } => DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
            Texels::Rgba8 { srgb: false } => DXGI_FORMAT_R8G8B8A8_UNORM,
            Texels::RgbaHalf => DXGI_FORMAT_R16G16B16A16_FLOAT,
        }
    }

    pub fn size(self) -> usize {
        match self {
            Texels::Rgba8 { .. } => 4,
            Texels::RgbaHalf => 8,
        }
    }
}

/// A texture to draw from; rows bottom to top.
pub struct Picture {
    pub size: (u32, u32),
    pub texels: Texels,
    pub data: Vec<u8>,
    /// Samples smaller versions of it when drawn smaller.
    pub mipmaps: bool,
    pub sampler: SamplerKey,
}

/// A material and what it draws.
#[derive(Default)]
pub struct Painting {
    /// ShaderLab source; empty to copy `_MainTex`.
    pub shader: String,
    /// All of the shader's passes, one after another, if `None`.
    pub pass: Option<usize>,
    pub keywords: Vec<String>,
    pub floats: Vec<(String, f32)>,
    pub vectors: Vec<(String, [f32; 4])>,
    /// Rows, then columns.
    pub matrices: Vec<(String, Mat4)>,
    /// Pictures and canvases by the property that shows them.
    pub textures: BTreeMap<String, u32>,
}

struct Kept {
    size: (u32, u32),
    sampler: SamplerKey,
    /// A canvas can be drawn into and read.
    canvas: Option<(Target, Texels)>,
}

type VariantKey = (String, usize, Vec<String>);

struct Prepared {
    key: VariantKey,
    textures: BTreeMap<String, u32>,
    state: PassState,
    layout: PassLayout,
    id: usize,
}

/// A graphics device with the pictures and canvases given to it, each under a number.
pub struct Blitter {
    dx: Dx11,
    compiler: ShaderCompiler,
    library: Arc<ShaderLibrary>,
    kept: HashMap<u32, Kept>,
    shaders: HashMap<String, ShaderSource>,
    variants: HashMap<VariantKey, PassVariant>,
    /// Islands of an atlas are drawn one by one with the same material.
    prepared: Option<Prepared>,
    quad: [Option<ID3D11Buffer>; 1 + CHANNELS],
    indices: ID3D11Buffer,
}

impl Blitter {
    /// Uses the graphics card, or the processor on a PC without one.
    pub fn new(
        env: Environment,
        cache_dir: PathBuf,
        library: Arc<ShaderLibrary>,
    ) -> Result<Self, String> {
        let dev = D3d11::new().or_else(|_| D3d11::software())?;
        let camera = CameraTarget {
            hdr: false,
            msaa: 1,
        };
        let mut dx = Dx11::new(Arc::new(dev), camera)?;
        dx.channel_defaults(4)?;
        let d = &dx.dev.device;
        let indices: Vec<u8> = (COLLECTOR_INDICES.iter())
            .flat_map(|i| i.to_le_bytes())
            .collect();
        let indices = immutable_buffer(d, &indices, D3D11_BIND_INDEX_BUFFER)?;
        let [deformed, uv0, _] = collector_quad(&[[0.0; 3]; 4]);
        let mut quad: [Option<ID3D11Buffer>; 1 + CHANNELS] = std::array::from_fn(|slot| {
            let is_color = slot == 1;
            Some(dx.channel_defaults[usize::from(!is_color)].clone())
        });
        quad[0] = Some(immutable_buffer(d, &deformed, D3D11_BIND_VERTEX_BUFFER)?);
        quad[2] = Some(immutable_buffer(d, &uv0, D3D11_BIND_VERTEX_BUFFER)?);
        Ok(Blitter {
            dx,
            compiler: ShaderCompiler { env, cache_dir },
            library,
            kept: HashMap::new(),
            shaders: HashMap::new(),
            variants: HashMap::new(),
            prepared: None,
            quad,
            indices,
        })
    }

    /// Keeps `picture` as number `id`, in place of what had it before.
    pub fn show(&mut self, id: u32, picture: Picture) -> Result<(), String> {
        let (width, height) = picture.size;
        let needed = width as usize * height as usize * picture.texels.size();
        if width == 0 || height == 0 || picture.data.len() != needed {
            return Err(format!("a {width}x{height} texture has {needed} bytes"));
        }
        let mut data = TextureData {
            settings: ImportSettings::default(),
            layers: Vec::new(),
            encoded: None,
        };
        match picture.texels {
            Texels::Rgba8 { srgb } => {
                data.settings.srgb = srgb;
                let rgba = picture.data;
                let image = Image {
                    width,
                    height,
                    rgba,
                };
                data.layers.push(match picture.mipmaps {
                    true => mip_chain(image, srgb),
                    false => vec![image],
                });
            }
            Texels::RgbaHalf => {
                data.encoded = Some(Encoded {
                    format: wgpu::TextureFormat::Rgba16Float,
                    size: picture.size,
                    layers: 1,
                    levels: vec![picture.data],
                });
            }
        }
        self.dx.upload_texture(&id.to_string(), &data)?;
        self.keep(id, picture.size, picture.sampler, None);
        Ok(())
    }

    /// Makes an empty canvas of the color `fill`.
    pub fn stretch(
        &mut self,
        id: u32,
        size: (u32, u32),
        texels: Texels,
        sampler: SamplerKey,
        fill: [f32; 4],
    ) -> Result<(), String> {
        let made = color_target(&self.dx.dev.device, size, texels.format(), 1, true)?;
        let view = Texture {
            srv: made.srv.clone().ok_or("no view")?,
            _texture: made.texture.cast().map_err(err("texture"))?,
        };
        {
            let ctx = self.dx.dev.ctx.lock().unwrap();
            // SAFETY: a view of this device, under the context lock.
            unsafe {
                ctx.ClearRenderTargetView(made.rtv.as_ref().ok_or("no view")?, &fill);
            }
        }
        self.dx.textures.insert(id.to_string(), view);
        self.keep(id, size, sampler, Some((made, texels)));
        Ok(())
    }

    fn keep(
        &mut self,
        id: u32,
        size: (u32, u32),
        sampler: SamplerKey,
        canvas: Option<(Target, Texels)>,
    ) {
        // It may have the replaced texture's view.
        self.prepared = None;
        let kept = Kept {
            size,
            sampler,
            canvas,
        };
        self.kept.insert(id, kept);
    }

    pub fn forget(&mut self, id: u32) {
        self.prepared = None;
        self.kept.remove(&id);
        self.dx.textures.remove(&id.to_string());
    }

    /// Paints over all of canvas `id`.
    pub fn paint(&mut self, id: u32, painting: &Painting) -> Result<(), String> {
        let text = match painting.shader.is_empty() {
            true => COPY_SHADER,
            false => &painting.shader,
        };
        if !self.shaders.contains_key(text) {
            let dir = self.compiler.env.project_root.clone().unwrap_or_default();
            let source = ShaderSource::parse(text, &dir, &self.library)?;
            self.shaders.insert(text.to_string(), source);
        }
        let sub = self.shaders[text]
            .subshader()
            .ok_or("the shader has no subshader")?;
        let all: Vec<usize> = passes(sub).iter().map(|(index, ..)| *index).collect();
        let chosen = match painting.pass {
            Some(pass) => vec![
                *all.get(pass)
                    .ok_or(format!("the shader has no pass {pass}"))?,
            ],
            None => all,
        };
        for pass in chosen {
            self.paint_pass(id, text, pass, painting)?;
        }
        Ok(())
    }

    fn paint_pass(
        &mut self,
        id: u32,
        text: &str,
        pass: usize,
        painting: &Painting,
    ) -> Result<(), String> {
        let source = &self.shaders[text];
        let key = (text.to_string(), pass, painting.keywords.clone());
        if !self.variants.contains_key(&key) {
            let compiled = self
                .compiler
                .pass_variant(source, pass, &painting.keywords, &[])?;
            self.variants.insert(key.clone(), compiled);
        }
        let variant = &self.variants[&key];
        let values = self.values_of(source, painting);
        let target = PassTarget::Camera(self.dx.camera);
        let state = layout::resolve_state(&variant.state, &values, target);
        let is_prepared = self
            .prepared
            .as_ref()
            .is_some_and(|p| p.key == key && p.textures == painting.textures && p.state == state);
        if !is_prepared {
            let texture = |name: &str, _| {
                let id = painting.textures.get(name)?;
                let sampler = self.kept.get(id)?.sampler;
                let info = TexInfo {
                    sampler,
                    cube: false,
                };
                Some((TexSource::Asset(id.to_string()), info))
            };
            let layout = layout_pass(variant, &values, &texture, &source.shader, target)?;
            self.dx.passes.clear();
            let id = self.dx.build_pass(&layout)?;
            self.prepared = Some(Prepared {
                key,
                textures: painting.textures.clone(),
                state,
                layout,
                id,
            });
        }
        self.draw(id, &values, painting)
    }

    fn values_of(&self, source: &ShaderSource, painting: &Painting) -> MaterialValues {
        let mut material = MaterialAsset::default();
        material.material.floats = painting.floats.to_vec();
        material.material.colors = painting.vectors.to_vec();
        material.material.valid_keywords = painting.keywords.clone();
        let mut values = MaterialValues::new(&source.shader, &material, &|property| {
            Some(self.kept.get(painting.textures.get(property)?)?.size)
        });
        // Those come from a material's own list of textures otherwise.
        let placements = painting.vectors.iter().filter(|(n, _)| n.ends_with("_ST"));
        for (name, placement) in placements {
            values.values.insert(name.clone(), placement.to_vec());
        }
        values
    }

    fn draw(&self, id: u32, values: &MaterialValues, painting: &Painting) -> Result<(), String> {
        let kept = self.kept.get(&id).ok_or("no such canvas")?;
        let (canvas, _) = kept.canvas.as_ref().ok_or("only canvases are painted")?;
        let prepared = self.prepared.as_ref().ok_or("nothing to paint with")?;
        let mut common = fullscreen_values();
        // Render textures are upside down on D3D.
        common.insert("_ProjectionParams", Val::V(vec![-1.0, -1.0, 100.0, 0.01]));
        let look = |name: &str| {
            let matrix = || painting.matrices.iter().find(|(n, _)| n == name);
            let own = || values.values.get(name).map(|v| Val::V(v.clone()));
            matrix()
                .map(|(_, m)| Val::M(*m))
                .or_else(own)
                .or_else(|| common.get(name).cloned())
        };
        let d = &self.dx.dev.device;
        let buffers = (prepared.layout.cbuffers.iter())
            .map(|cb| immutable_buffer(d, &fill(cb, &look), D3D11_BIND_CONSTANT_BUFFER))
            .collect::<Result<Vec<_>, _>>()?;
        let pass = &self.dx.passes[prepared.id];
        let tables: Vec<CbTable> = (pass.stages.iter())
            .map(|s| {
                let of = |k: &Option<usize>| k.map(|k| buffers[k].clone());
                s.cbuffers.iter().map(of).collect()
            })
            .collect();
        let ctx = self.dx.dev.ctx.lock().unwrap();
        // SAFETY: every object belongs to this device, and the slices outlive the calls.
        unsafe {
            ctx.ClearState();
            ctx.OMSetRenderTargets(Some(std::slice::from_ref(&canvas.rtv)), None);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: kept.size.0 as f32,
                Height: kept.size.1 as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.dx.bind_pass(&ctx, pass, &|_| None);
            bind_cbuffers(&ctx, &tables);
            ctx.IASetVertexBuffers(
                0,
                self.quad.len() as u32,
                Some(self.quad.as_ptr()),
                Some(STRIDES.as_ptr()),
                Some([0u32; 1 + CHANNELS].as_ptr()),
            );
            ctx.IASetIndexBuffer(&self.indices, DXGI_FORMAT_R32_UINT, 0);
            ctx.DrawIndexed(COLLECTOR_INDICES.len() as u32, 0, 0);
            ctx.ClearState();
        }
        Ok(())
    }

    /// The texels of canvas `id`, bottom row first.
    pub fn read(&self, id: u32) -> Result<Vec<u8>, String> {
        let kept = self.kept.get(&id).ok_or("no such canvas")?;
        let (canvas, texels) = kept.canvas.as_ref().ok_or("only canvases are read")?;
        let row = kept.size.0 as usize * texels.size();
        let rows = kept.size.1 as usize;
        let ctx = self.dx.dev.ctx.lock().unwrap();
        let mut out = Vec::with_capacity(row * rows);
        // SAFETY: the staging texture has the canvas's size and format, and its rows are only
        // read while it is mapped.
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            canvas.texture.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut staging = None;
            (self.dx.dev.device)
                .CreateTexture2D(&desc, None, Some(&mut staging))
                .map_err(err("staging texture"))?;
            let staging = staging.ok_or("no texture")?;
            ctx.CopyResource(&staging, &canvas.texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
                .map_err(err("reading a texture"))?;
            let pitch = map.RowPitch as usize;
            for y in 0..rows {
                let start = map.pData.cast::<u8>().add(y * pitch);
                out.extend_from_slice(std::slice::from_raw_parts(start, row));
            }
            ctx.Unmap(&staging, 0);
        }
        Ok(out)
    }
}

#[cfg(all(test, feature = "gpu-tests"))]
mod tests {
    use super::*;

    const PLACED: &str = r#"Shader "Test/Placed" {
        Properties { _MainTex ("Texture", 2D) = "white" {} _Tint ("Tint", Color) = (1, 1, 1, 1) }
        SubShader { Cull Off ZWrite Off ZTest Always Pass {
            CGPROGRAM
            #pragma vertex vert
            #pragma fragment frag
            #include "UnityCG.cginc"
            struct Corner { float4 vertex : POSITION; float2 uv : TEXCOORD0; };
            sampler2D _MainTex;
            float4 _Tint;
            float4x4 _Place;
            Corner vert(Corner v) {
                v.vertex = UnityObjectToClipPos(mul(_Place, v.vertex));
                return v;
            }
            float4 frag(Corner i) : SV_Target { return tex2D(_MainTex, i.uv) * _Tint; }
            ENDCG
        } }
    }"#;

    fn blitter(name: &str) -> Blitter {
        let builtin = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/large/builtin_shaders-2022.3.22f1"
        );
        let env = Environment {
            cg_includes: PathBuf::from(builtin).join("CGIncludes"),
            project_root: None,
            linear: true,
        };
        let cache = std::env::temp_dir().join(format!("unbound-blit-{name}"));
        Blitter::new(env, cache, Arc::default()).unwrap()
    }

    /// Red below left, green below right, blue above left, white above right.
    fn corners() -> Picture {
        Picture {
            size: (2, 2),
            texels: Texels::Rgba8 { srgb: true },
            data: [
                [255, 0, 0, 255],
                [0, 200, 0, 255],
                [0, 0, 100, 255],
                [255; 4],
            ]
            .concat(),
            mipmaps: false,
            sampler: SamplerKey::from_import(0, [1, 1], 1),
        }
    }

    #[test]
    fn a_copy_is_the_same_picture() {
        let mut b = blitter("copy");
        let srgb = Texels::Rgba8 { srgb: true };
        b.show(1, corners()).unwrap();
        b.stretch(2, (2, 2), srgb, corners().sampler, [0.0; 4])
            .unwrap();
        let painting = Painting {
            textures: [("_MainTex".to_string(), 1)].into(),
            ..Painting::default()
        };
        b.paint(2, &painting).unwrap();
        assert_eq!(b.read(2).unwrap(), corners().data);
    }

    #[test]
    fn a_material_places_and_tints_what_it_draws() {
        let mut b = blitter("place");
        let plain = Texels::Rgba8 { srgb: false };
        b.show(1, corners()).unwrap();
        b.stretch(2, (4, 4), plain, corners().sampler, [0.0; 4])
            .unwrap();
        let mut painting = Painting {
            shader: PLACED.into(),
            vectors: vec![("_Tint".into(), [0.0, 1.0, 1.0, 1.0])],
            textures: [("_MainTex".to_string(), 1)].into(),
            ..Painting::default()
        };
        // Half as large, in the upper right quarter.
        let place = [
            [0.5, 0.0, 0.0, 0.5],
            [0.0, 0.5, 0.0, 0.5],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        painting.matrices = vec![("_Place".into(), place)];
        b.paint(2, &painting).unwrap();
        let painted = b.read(2).unwrap();
        let at = |x: usize, y: usize| &painted[(y * 4 + x) * 4..][..4];
        assert_eq!(at(1, 1), [0; 4], "nothing is drawn beside it");
        assert_eq!(at(2, 2), [0, 0, 0, 255], "red without its red");
        assert_eq!(at(3, 3), [0, 255, 255, 255]);
        // sRGB 200 is 0.578 of full light, which this canvas keeps as it is.
        assert!(at(3, 2)[1].abs_diff(147) <= 1, "{:?}", at(3, 2));
    }
}
