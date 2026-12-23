//! ShaderLab (`.shader`) parser: the structure around the HLSL programs (properties,
//! subshaders, passes, tags, render-state commands, program blocks, fallback). Program text is
//! kept verbatim for `shader-compiler`; `#pragma` lines are read by [`pragmas`]. Render-state
//! commands are kept generic ([`StateCommand`]) and interpreted by the consumer.

mod conditions;
pub mod fixed;
mod lex;
pub mod pragmas;
pub mod surface;

use lex::{Lexer, Tok};

/// A parsed `.shader` file.
#[derive(Debug, Clone, PartialEq)]
pub struct Shader {
    /// `Shader "<name>"`.
    pub name: String,
    /// `Properties { ... }`.
    pub properties: Vec<Property>,
    /// `SubShader { ... }` blocks, in order.
    pub subshaders: Vec<SubShader>,
    /// `Fallback "<name>"`; `None` for none or `Fallback Off`.
    pub fallback: Option<String>,
    /// `Fallback Off` was written (Unity then sets `m_DisableNoSubshadersMessage`).
    pub fallback_off: bool,
    /// `CustomEditor "<class>"`.
    pub custom_editor: Option<String>,
    /// `CustomEditorForRenderPipeline "<class>" "<pipeline>"`.
    pub custom_editor_for_pipelines: Vec<(String, String)>,
    /// `Dependency "<name>" = "<shader>"`.
    pub dependencies: Vec<(String, String)>,
    /// `CGINCLUDE`/`HLSLINCLUDE` blocks at shader level.
    pub includes: Vec<ProgramBlock>,
}

/// Texture dimension of a texture property (Unity `TextureDimension`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexDim {
    /// `Any`.
    Any = 1,
    /// `2D`.
    Tex2D = 2,
    /// `3D`.
    Tex3D = 3,
    /// `Cube`.
    Cube = 4,
    /// `2DArray`.
    Tex2DArray = 5,
    /// `CubeArray`.
    CubeArray = 6,
}

/// Property type.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PropertyKind {
    /// `Color`.
    Color,
    /// `Vector`.
    Vector,
    /// `Float`.
    Float,
    /// `Range(min, max)`.
    Range(f32, f32),
    /// `Int` (legacy; a float property in Unity).
    Int,
    /// `Integer` (a real integer property).
    Integer,
    /// A texture.
    Texture(TexDim),
}

/// A property declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct Property {
    /// `[Attribute]` texts without brackets, in order, e.g. `HideInInspector`, `Enum(A,1,B,2)`.
    pub attributes: Vec<String>,
    /// `_Name`.
    pub name: String,
    /// Display name.
    pub description: String,
    /// Type.
    pub kind: PropertyKind,
    /// Default: number (`Float`, `Range`, `Int`, `Integer`), 4 numbers (`Color`, `Vector`), or
    /// 0s for textures.
    pub default: [f32; 4],
    /// Default texture name (`"white"`, `"bump"`, ...) for textures.
    pub default_texture: String,
}

/// A program block (`CGPROGRAM`/`HLSLPROGRAM`/`CGINCLUDE`/`HLSLINCLUDE`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramBlock {
    /// CG (Unity prepends its standard includes) or HLSL.
    pub hlsl: bool,
    /// Text between the markers, verbatim.
    pub text: String,
    /// 1-based line of the first text line in the .shader file.
    pub line: u32,
}

/// A render-state argument.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    /// A bare word: `Off`, `SrcAlpha`, `LEqual`, ...
    Word(String),
    /// A number.
    Number(f32),
    /// `[_Property]` reference.
    Property(String),
    /// A parenthesised group, e.g. a fixed-function color `(1, 1, 1, 1)`.
    Group(Vec<Arg>),
    /// A quoted string.
    Str(String),
}

/// A render-state command: `Cull Off`, `Blend 0 SrcAlpha OneMinusSrcAlpha`,
/// `Stencil { Ref 1 Comp Always }`, ...
#[derive(Debug, Clone, PartialEq)]
pub struct StateCommand {
    /// Command name as written.
    pub name: String,
    /// Arguments, commas dropped.
    pub args: Vec<Arg>,
    /// Nested commands (`Stencil { ... }`, `Fog { ... }`, ...).
    pub block: Vec<StateCommand>,
}

/// `SubShader { ... }`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SubShader {
    /// `Tags { "K" = "V" }`, in order.
    pub tags: Vec<(String, String)>,
    /// `LOD n`.
    pub lod: i32,
    /// State commands at subshader level (apply to every pass).
    pub state: Vec<StateCommand>,
    /// Passes, in order.
    pub passes: Vec<Pass>,
    /// A program directly in the SubShader: a surface shader (`#pragma surface`), which Unity
    /// expands into passes.
    pub surface: Option<ProgramBlock>,
    /// Include blocks at subshader level.
    pub includes: Vec<ProgramBlock>,
}

/// A pass.
#[derive(Debug, Clone, PartialEq)]
pub enum Pass {
    /// `Pass { ... }`.
    Normal(NormalPass),
    /// `UsePass "Shader/PASSNAME"`.
    Use(String),
    /// `GrabPass { ["_Name"] }`.
    Grab {
        /// Texture name; `None` = `_GrabTexture` per object.
        texture: Option<String>,
        /// Tags.
        tags: Vec<(String, String)>,
        /// Name.
        name: Option<String>,
    },
}

/// `Pass { ... }`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NormalPass {
    /// `Name "..."`.
    pub name: Option<String>,
    /// Tags.
    pub tags: Vec<(String, String)>,
    /// State commands.
    pub state: Vec<StateCommand>,
    /// The program; for a fixed-function pass one that does the same, or `None` when it
    /// does something we can't express.
    pub program: Option<ProgramBlock>,
    /// Include blocks at pass level.
    pub includes: Vec<ProgramBlock>,
    /// For a pass that took the place of a `UsePass`: the directory of its own shader. Its
    /// tags, state and includes are then complete, and those around it don't apply.
    pub used_from: Option<std::path::PathBuf>,
}

impl NormalPass {
    /// Its tags, then those it gets from its subshader.
    pub fn tags_in<'a>(&'a self, sub: &'a SubShader) -> impl Iterator<Item = &'a (String, String)> {
        let own = self.used_from.is_some();
        self.tags
            .iter()
            .chain(sub.tags.iter().filter(move |_| !own))
    }

    /// State commands in the order they apply: its subshader's, then its own.
    pub fn state_in<'a>(&'a self, sub: &'a SubShader) -> impl Iterator<Item = &'a StateCommand> {
        let own = self.used_from.is_some();
        (sub.state.iter().filter(move |_| !own)).chain(&self.state)
    }
}

impl Shader {
    /// Pass `name` (case ignored, as Unity keeps names in upper case), as a `UsePass` takes it
    /// from this shader, whose file is in `dir`.
    pub fn used_pass(&self, name: &str, dir: &std::path::Path) -> Option<NormalPass> {
        self.subshaders.iter().find_map(|sub| {
            let pass = sub.passes.iter().find_map(|p| match p {
                Pass::Normal(p) if p.name.as_deref().is_some_and(|n| eq(n, name)) => Some(p),
                _ => None,
            })?;
            let mut tags = sub.tags.clone();
            tags.retain(|(k, _)| !pass.tags.iter().any(|(p, _)| eq(p, k)));
            tags.extend(pass.tags.iter().cloned());
            let includes = self.includes.iter().chain(&sub.includes);
            Some(NormalPass {
                name: pass.name.clone(),
                tags,
                state: sub.state.iter().chain(&pass.state).cloned().collect(),
                program: pass.program.clone(),
                includes: includes.chain(&pass.includes).cloned().collect(),
                used_from: Some(dir.to_path_buf()),
            })
        })
    }

    /// The text Unity compiles for a pass program: include blocks of the shader, subshader and
    /// pass of the same language (CG with CG, HLSL with HLSL), then the program.
    pub fn program_source(&self, sub: &SubShader, pass: &NormalPass) -> Option<String> {
        let p = pass.program.as_ref()?;
        let mut s = String::new();
        let own = pass.used_from.is_some();
        for b in self
            .includes
            .iter()
            .chain(&sub.includes)
            .filter(|_| !own)
            .chain(&pass.includes)
            .filter(|b| b.hlsl == p.hlsl)
        {
            s.push_str(&b.text);
        }
        s.push_str(&p.text);
        Some(s)
    }
}

/// Parse error with a 1-based line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// Line.
    pub line: u32,
    /// Message.
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

/// Words that start a command (pass/subshader/stencil level), never an argument.
const COMMANDS: &[&str] = &[
    "Cull",
    "ZWrite",
    "ZTest",
    "ZClip",
    "Blend",
    "BlendOp",
    "ColorMask",
    "Offset",
    "Stencil",
    "AlphaToMask",
    "Conservative",
    "Lighting",
    "SeparateSpecular",
    "ColorMaterial",
    "AlphaTest",
    "Fog",
    "Material",
    "SetTexture",
    "BindChannels",
    "Bind",
    "Color",
    "Mode",
    "Density",
    "Range",
    "Diffuse",
    "Ambient",
    "Specular",
    "Shininess",
    "Emission",
    "Tags",
    "Name",
    "LOD",
    "Pass",
    "UsePass",
    "GrabPass",
    "Ref",
    "ReadMask",
    "WriteMask",
    "Comp",
    "Fail",
    "ZFail",
    "CompFront",
    "PassFront",
    "FailFront",
    "ZFailFront",
    "CompBack",
    "PassBack",
    "FailBack",
    "ZFailBack",
];

/// State and tags of enclosing `Category` blocks.
#[derive(Debug, Clone, Default)]
struct Category {
    state: Vec<StateCommand>,
    tags: Vec<(String, String)>,
}

struct Parser<'a> {
    lx: Lexer<'a>,
    peeked: Option<(Tok, u32)>,
}

fn eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl<'a> Parser<'a> {
    fn err<T>(&self, line: u32, message: impl Into<String>) -> Result<T> {
        Err(Error {
            line,
            message: message.into(),
        })
    }

    fn next(&mut self) -> Result<(Tok, u32)> {
        match self.peeked.take() {
            Some(t) => Ok(t),
            None => self.lx.next(),
        }
    }

    fn peek(&mut self) -> Result<&(Tok, u32)> {
        if self.peeked.is_none() {
            self.peeked = Some(self.lx.next()?);
        }
        Ok(self.peeked.as_ref().expect("peeked"))
    }

    fn expect(&mut self, want: Tok) -> Result<u32> {
        let (t, line) = self.next()?;
        if t == want {
            Ok(line)
        } else {
            self.err(line, format!("expected {want:?}, found {t:?}"))
        }
    }

    fn string(&mut self) -> Result<String> {
        match self.next()? {
            (Tok::Str(s), _) => Ok(s),
            (t, line) => self.err(line, format!("expected a string, found {t:?}")),
        }
    }

    fn number(&mut self) -> Result<f32> {
        match self.next()? {
            (Tok::Number(n), _) => Ok(n),
            (t, line) => self.err(line, format!("expected a number, found {t:?}")),
        }
    }

    fn shader(&mut self) -> Result<Shader> {
        match self.next()? {
            (Tok::Word(w), _) if eq(&w, "Shader") => {}
            (t, line) => return self.err(line, format!("expected `Shader`, found {t:?}")),
        }
        let mut s = Shader {
            name: self.string()?,
            properties: Vec::new(),
            subshaders: Vec::new(),
            fallback: None,
            fallback_off: false,
            custom_editor: None,
            custom_editor_for_pipelines: Vec::new(),
            dependencies: Vec::new(),
            includes: Vec::new(),
        };
        self.expect(Tok::Open)?;
        self.shader_body(&mut s, &Category::default())?;
        match self.next()? {
            (Tok::Eof, _) => Ok(s),
            (t, line) => self.err(line, format!("unexpected {t:?} after the shader")),
        }
    }

    /// Shader block contents up to the closing brace; `category` = state and tags of enclosing
    /// `Category` blocks, which apply to the subshaders inside (category tags first).
    fn shader_body(&mut self, s: &mut Shader, category: &Category) -> Result<()> {
        loop {
            let (t, line) = self.next()?;
            match t {
                Tok::Close => return Ok(()),
                Tok::Word(w) if eq(&w, "Properties") => {
                    self.expect(Tok::Open)?;
                    while !matches!(self.peek()?.0, Tok::Close) {
                        let p = self.property()?;
                        s.properties.push(p);
                    }
                    self.next()?;
                }
                Tok::Word(w) if eq(&w, "SubShader") => {
                    let mut sub = SubShader {
                        state: category.state.clone(),
                        tags: category.tags.clone(),
                        ..SubShader::default()
                    };
                    self.expect(Tok::Open)?;
                    self.subshader_body(&mut sub)?;
                    s.subshaders.push(sub);
                }
                Tok::Word(w) if eq(&w, "Category") => {
                    self.expect(Tok::Open)?;
                    let mut inner = category.clone();
                    loop {
                        match &self.peek()?.0 {
                            Tok::Word(w)
                                if eq(w, "SubShader") || eq(w, "Fallback") || eq(w, "Category") =>
                            {
                                break;
                            }
                            Tok::Word(w) if eq(w, "Tags") => {
                                self.next()?;
                                let tags = self.tags()?;
                                inner.tags.extend(tags);
                            }
                            Tok::Close => break,
                            _ => inner.state.push(self.state_command()?),
                        }
                    }
                    self.shader_body(s, &inner)?;
                }
                Tok::Word(w) if eq(&w, "Fallback") => {
                    (s.fallback, s.fallback_off) = match self.next()? {
                        (Tok::Str(n), _) => (Some(n), false),
                        (Tok::Word(w), _) if eq(&w, "Off") => (None, true),
                        (t, line) => return self.err(line, format!("bad Fallback {t:?}")),
                    };
                }
                Tok::Word(w) if eq(&w, "CustomEditor") => s.custom_editor = Some(self.string()?),
                Tok::Word(w) if eq(&w, "CustomEditorForRenderPipeline") => {
                    let class = self.string()?;
                    let pipeline = self.string()?;
                    s.custom_editor_for_pipelines.push((class, pipeline));
                }
                Tok::Word(w) if eq(&w, "Dependency") => {
                    let name = self.string()?;
                    self.expect(Tok::Eq)?;
                    let shader = self.string()?;
                    s.dependencies.push((name, shader));
                }
                Tok::Program(b, include) => s.includes.push(self.include(b, include, line)?),
                t => return self.err(line, format!("unexpected {t:?} in Shader")),
            }
        }
    }

    fn include(&self, b: ProgramBlock, include: bool, line: u32) -> Result<ProgramBlock> {
        if !include {
            return self.err(line, "program block outside a Pass");
        }
        Ok(b)
    }

    fn subshader_body(&mut self, sub: &mut SubShader) -> Result<()> {
        loop {
            match &self.peek()?.0 {
                Tok::Close => {
                    self.next()?;
                    return Ok(());
                }
                Tok::Word(w) if eq(w, "Tags") => {
                    self.next()?;
                    let tags = self.tags()?;
                    sub.tags.extend(tags);
                }
                Tok::Word(w) if eq(w, "LOD") => {
                    self.next()?;
                    sub.lod = self.number()? as i32;
                }
                Tok::Word(w) if eq(w, "Pass") => {
                    self.next()?;
                    self.expect(Tok::Open)?;
                    sub.passes.push(Pass::Normal(self.pass_body()?));
                }
                Tok::Word(w) if eq(w, "UsePass") => {
                    self.next()?;
                    sub.passes.push(Pass::Use(self.string()?));
                }
                Tok::Word(w) if eq(w, "GrabPass") => {
                    self.next()?;
                    self.expect(Tok::Open)?;
                    let (mut texture, mut tags, mut name) = (None, Vec::new(), None);
                    loop {
                        match self.next()? {
                            (Tok::Close, _) => break,
                            (Tok::Str(s), _) => texture = Some(s),
                            (Tok::Word(w), _) if eq(&w, "Tags") => tags = self.tags()?,
                            (Tok::Word(w), _) if eq(&w, "Name") => name = Some(self.string()?),
                            (t, line) => {
                                return self.err(line, format!("unexpected {t:?} in GrabPass"));
                            }
                        }
                    }
                    sub.passes.push(Pass::Grab {
                        texture,
                        tags,
                        name,
                    });
                }
                Tok::Program(..) => {
                    let (Tok::Program(b, include), line) = self.next()? else {
                        unreachable!()
                    };
                    if include {
                        sub.includes.push(b);
                    } else if sub.surface.is_some() {
                        return self.err(line, "second program block in a SubShader");
                    } else {
                        sub.surface = Some(b);
                    }
                }
                _ => sub.state.push(self.state_command()?),
            }
        }
    }

    fn pass_body(&mut self) -> Result<NormalPass> {
        let mut p = NormalPass::default();
        loop {
            match &self.peek()?.0 {
                Tok::Close => {
                    self.next()?;
                    return Ok(p);
                }
                Tok::Word(w) if eq(w, "Tags") => {
                    self.next()?;
                    p.tags = self.tags()?;
                }
                Tok::Word(w) if eq(w, "Name") => {
                    self.next()?;
                    p.name = Some(self.string()?);
                }
                Tok::Program(..) => {
                    let (Tok::Program(b, include), line) = self.next()? else {
                        unreachable!()
                    };
                    if include {
                        p.includes.push(b);
                    } else if p.program.is_some() {
                        return self.err(line, "second program block in a Pass");
                    } else {
                        p.program = Some(b);
                    }
                }
                _ => p.state.push(self.state_command()?),
            }
        }
    }

    fn tags(&mut self) -> Result<Vec<(String, String)>> {
        self.expect(Tok::Open)?;
        let mut tags = Vec::new();
        loop {
            match self.next()? {
                (Tok::Close, _) => return Ok(tags),
                (Tok::Str(k), _) => {
                    self.expect(Tok::Eq)?;
                    tags.push((k, self.string()?));
                }
                (t, line) => return self.err(line, format!("unexpected {t:?} in Tags")),
            }
        }
    }

    /// One state command: a word, then arguments until a known command word, a token on a
    /// later line (unless after a comma), or a closing brace. `Cull Off ZWrite Off` is two.
    fn state_command(&mut self) -> Result<StateCommand> {
        let (name, mut line) = match self.next()? {
            (Tok::Word(w), line) => (w, line),
            (t, line) => return self.err(line, format!("expected a command, found {t:?}")),
        };
        let mut cmd = StateCommand {
            name,
            args: Vec::new(),
            block: Vec::new(),
        };
        if eq(&cmd.name, "SetTexture") {
            cmd.args = self.texture_stage()?;
            return Ok(cmd);
        }
        loop {
            let (t, l) = self.peek()?.clone();
            if l != line && !matches!(t, Tok::Open) {
                break;
            }
            if let Tok::Word(w) = &t
                && COMMANDS.iter().any(|c| eq(c, w))
            {
                break;
            }
            match t {
                Tok::Open => {
                    self.next()?;
                    while !matches!(self.peek()?.0, Tok::Close) {
                        cmd.block.push(self.state_command()?);
                    }
                    self.next()?;
                    break;
                }
                Tok::Comma => {
                    self.next()?;
                    line = self.peek()?.1;
                }
                Tok::Word(w) => {
                    self.next()?;
                    cmd.args.push(Arg::Word(w));
                }
                Tok::Number(n) => {
                    self.next()?;
                    cmd.args.push(Arg::Number(n));
                }
                Tok::Str(s) => {
                    self.next()?;
                    cmd.args.push(Arg::Str(s));
                }
                Tok::LBracket => {
                    self.next()?;
                    let name = match self.next()? {
                        (Tok::Word(w), _) => w,
                        (t, line) => return self.err(line, format!("bad property ref {t:?}")),
                    };
                    self.expect(Tok::RBracket)?;
                    cmd.args.push(Arg::Property(name));
                }
                Tok::LParen => {
                    self.next()?;
                    cmd.args.push(Arg::Group(self.group()?));
                }
                _ => break,
            }
        }
        Ok(cmd)
    }

    /// `[_Texture] { ... }`: the property and the text of the block, which has a grammar of
    /// its own.
    fn texture_stage(&mut self) -> Result<Vec<Arg>> {
        self.expect(Tok::LBracket)?;
        let texture = match self.next()? {
            (Tok::Word(w), _) => Arg::Property(w),
            (t, line) => return self.err(line, format!("bad property ref {t:?}")),
        };
        self.expect(Tok::RBracket)?;
        if !matches!(self.peek()?.0, Tok::Open) {
            return Ok(vec![texture]);
        }
        self.next()?;
        Ok(vec![texture, Arg::Str(self.lx.raw_until('}')?)])
    }

    /// Arguments up to the matching `)`.
    fn group(&mut self) -> Result<Vec<Arg>> {
        let mut args = Vec::new();
        loop {
            match self.next()? {
                (Tok::RParen, _) => return Ok(args),
                (Tok::Comma, _) => {}
                (Tok::Word(w), _) => args.push(Arg::Word(w)),
                (Tok::Number(n), _) => args.push(Arg::Number(n)),
                (Tok::Str(s), _) => args.push(Arg::Str(s)),
                (Tok::LParen, _) => args.push(Arg::Group(self.group()?)),
                (Tok::LBracket, _) => {
                    let name = match self.next()? {
                        (Tok::Word(w), _) => w,
                        (t, line) => return self.err(line, format!("bad property ref {t:?}")),
                    };
                    self.expect(Tok::RBracket)?;
                    args.push(Arg::Property(name));
                }
                (t, line) => return self.err(line, format!("unexpected {t:?} in ( )")),
            }
        }
    }

    fn property(&mut self) -> Result<Property> {
        let mut attributes = Vec::new();
        while matches!(self.peek()?.0, Tok::LBracket) {
            self.next()?;
            attributes.push(self.lx.raw_until(']')?.trim().to_string());
        }
        let (name, line) = match self.next()? {
            (Tok::Word(w), line) => (w, line),
            (t, line) => return self.err(line, format!("expected a property name, found {t:?}")),
        };
        self.expect(Tok::LParen)?;
        let description = self.string()?;
        self.expect(Tok::Comma)?;
        let kind = match self.next()? {
            (Tok::Word(w), _) => match w.to_ascii_lowercase().as_str() {
                "color" => PropertyKind::Color,
                "vector" => PropertyKind::Vector,
                "float" => PropertyKind::Float,
                "int" => PropertyKind::Int,
                "integer" => PropertyKind::Integer,
                "range" => {
                    self.expect(Tok::LParen)?;
                    let min = self.number()?;
                    self.expect(Tok::Comma)?;
                    let max = self.number()?;
                    self.expect(Tok::RParen)?;
                    PropertyKind::Range(min, max)
                }
                "2d" => PropertyKind::Texture(TexDim::Tex2D),
                "3d" => PropertyKind::Texture(TexDim::Tex3D),
                "cube" => PropertyKind::Texture(TexDim::Cube),
                "2darray" => PropertyKind::Texture(TexDim::Tex2DArray),
                "cubearray" => PropertyKind::Texture(TexDim::CubeArray),
                "any" => PropertyKind::Texture(TexDim::Any),
                // Legacy `Rect` textures load as 2D.
                "rect" => PropertyKind::Texture(TexDim::Tex2D),
                _ => return self.err(line, format!("unknown property type {w}")),
            },
            (Tok::Number(n), _) if n == 2.0 || n == 3.0 => {
                // `2D`/`3D` lex as a number followed by a word.
                match self.next()? {
                    (Tok::Word(w), _) if eq(&w, "D") => {}
                    (Tok::Word(w), _) if eq(&w, "DArray") && n == 2.0 => {
                        self.expect(Tok::RParen)?;
                        return self.property_default(
                            attributes,
                            name,
                            description,
                            PropertyKind::Texture(TexDim::Tex2DArray),
                        );
                    }
                    (t, line) => return self.err(line, format!("bad property type {t:?}")),
                }
                PropertyKind::Texture(if n == 2.0 {
                    TexDim::Tex2D
                } else {
                    TexDim::Tex3D
                })
            }
            (t, line) => return self.err(line, format!("bad property type {t:?}")),
        };
        self.expect(Tok::RParen)?;
        self.property_default(attributes, name, description, kind)
    }

    fn property_default(
        &mut self,
        attributes: Vec<String>,
        name: String,
        description: String,
        kind: PropertyKind,
    ) -> Result<Property> {
        self.expect(Tok::Eq)?;
        let mut default = [0.0; 4];
        let mut default_texture = String::new();
        match kind {
            PropertyKind::Color | PropertyKind::Vector => {
                self.expect(Tok::LParen)?;
                for (i, d) in default.iter_mut().enumerate() {
                    if i > 0 {
                        if matches!(self.peek()?.0, Tok::RParen) {
                            break;
                        }
                        self.expect(Tok::Comma)?;
                    }
                    *d = self.number()?;
                }
                self.expect(Tok::RParen)?;
            }
            PropertyKind::Texture(_) => {
                default_texture = self.string()?;
                if matches!(self.peek()?.0, Tok::Open) {
                    self.next()?;
                    // Legacy texture options (`TexGen ...`); ignored.
                    while !matches!(self.next()?.0, Tok::Close | Tok::Eof) {}
                }
            }
            _ => default[0] = self.number()?,
        }
        Ok(Property {
            attributes,
            name,
            description,
            kind,
            default,
            default_texture,
        })
    }
}

/// Parses a `.shader` file.
pub fn parse(text: &str) -> Result<Shader> {
    let mut shader = Parser {
        lx: Lexer::new(text),
        peeked: None,
    }
    .shader()?;
    fixed::write_programs(&mut shader);
    Ok(shader)
}
