//! Keyword variants of a shader pass, the way Unity 2022.3 enumerates them for a d3d11 player
//! build in a VR (VRChat) project: `multi_compile`/`shader_feature` sets, Unity's built-in
//! shorthand sets after its default build stripping, and the stereo variants. Rules come from
//! the Ref/Keywords, Ref/KeywordsMix and Standard fixtures (docs/formats/unity-shader.md,
//! "Keywords").

use shaderlab::pragmas::{BuiltinSet, KeywordSet, Pragmas, SetKind};

/// Keywords Unity declares on every shader in a VR project, in `m_KeywordNames` order.
pub const STEREO_KEYWORDS: [&str; 4] = [
    "STEREO_INSTANCING_ON",
    "UNITY_SINGLE_PASS_STEREO",
    "STEREO_MULTIVIEW_ON",
    "STEREO_CUBEMAP_RENDER_ON",
];

/// The stereo variants compiled for d3d11 (multiview and cubemap are GLES/other only).
const STEREO_OPTIONS: [&[&str]; 3] = [
    &[],
    &["STEREO_INSTANCING_ON"],
    &["UNITY_SINGLE_PASS_STEREO"],
];

/// A program stage that keyword sets can be limited to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KwStage {
    /// Vertex program.
    Vertex,
    /// Fragment program.
    Fragment,
    /// Geometry program.
    Geometry,
    /// Hull program.
    Hull,
    /// Domain program.
    Domain,
}

impl KwStage {
    fn suffix(self) -> &'static str {
        match self {
            KwStage::Vertex => "vertex",
            KwStage::Fragment => "fragment",
            KwStage::Geometry => "geometry",
            KwStage::Hull => "hull",
            KwStage::Domain => "domain",
        }
    }
}

/// A keyword of a `_local` set.
pub const LOCAL: i64 = 1;
/// A keyword programs read while they run (`dynamic_branch`; Ref/Dynamic).
pub const DYNAMIC: i64 = 2;

/// The shader's keyword table (`m_KeywordNames` / `m_KeywordFlags`), filled pass by pass.
#[derive(Debug, Clone)]
pub struct KeywordTable {
    /// Names, index = keyword index.
    pub names: Vec<String>,
    /// Flags: [`LOCAL`], [`DYNAMIC`].
    pub flags: Vec<i64>,
}

impl Default for KeywordTable {
    fn default() -> Self {
        KeywordTable {
            names: STEREO_KEYWORDS.iter().map(|s| s.to_string()).collect(),
            flags: vec![0; STEREO_KEYWORDS.len()],
        }
    }
}

impl KeywordTable {
    /// Index of `name`, adding it if new.
    pub fn index(&mut self, name: &str, flags: i64) -> usize {
        if let Some(i) = self.names.iter().position(|n| n == name) {
            return i;
        }
        self.names.push(name.to_string());
        self.flags.push(flags);
        self.names.len() - 1
    }

    /// Index of a keyword already in the table.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| n == name)
    }
}

/// One dimension of the variant space: each option is the keywords it enables.
type Dimension = Vec<Vec<String>>;

/// A keyword set as one stage sees it.
#[derive(Debug, Clone)]
struct StageSet {
    /// Keywords the set declares (into `m_SerializedKeywordStateMask` and the table).
    declared: Vec<String>,
    /// Flags of its keywords in the table.
    flags: i64,
    /// Variants kept after Unity's stripping; `None` for `shader_feature` sets, which are
    /// combined into one material-driven dimension, and for `dynamic_branch` sets, which make
    /// no variants.
    options: Option<Dimension>,
    /// The `shader_feature` set itself.
    feature: Option<Vec<String>>,
    /// A built-in lighting set (`multi_compile_fwdbase`, ...).
    lighting: bool,
    /// Sorting key for processing order.
    order: (u8, usize),
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn combos(list: &[&[&str]]) -> Dimension {
    list.iter().map(|c| words(c)).collect()
}

/// What a built-in shorthand declares for `stage`, and the variants a VRChat avatar build keeps
/// (fog modes, instancing and lightmap keywords are stripped: the project has no scene using
/// them and the avatar material does not enable instancing).
fn builtin_set(b: &BuiltinSet, stage: KwStage) -> Result<(Vec<String>, Dimension), String> {
    let noshadow = b.options.iter().any(|o| o == "noshadow");
    let name = match b.name.as_str() {
        "multi_compile_fwdadd_fullshadows" if noshadow => "multi_compile_fwdadd",
        n => n,
    };
    let (mut declared, mut kept) = whole_builtin_set(name, stage)?;
    for o in &b.options {
        let without = without_keywords(o)
            .ok_or_else(|| format!("#pragma {} {o}: option not supported yet", b.name))?;
        declared.retain(|k| !without.contains(&k.as_str()));
        kept.retain(|v| !v.iter().any(|k| without.contains(&k.as_str())));
    }
    Ok((declared, kept))
}

/// The keywords an option of a built-in set leaves out. [uncertain] only `noshadow` is checked
/// against Unity (Ref/SurfaceAlpha).
fn without_keywords(option: &str) -> Option<&'static [&'static str]> {
    Some(match option {
        "noshadow" => &[
            "SHADOWS_SCREEN",
            "SHADOWS_SHADOWMASK",
            "SHADOWS_DEPTH",
            "SHADOWS_CUBE",
            "SHADOWS_SOFT",
        ],
        "nolightmap" => &[
            "LIGHTMAP_ON",
            "DYNAMICLIGHTMAP_ON",
            "DIRLIGHTMAP_COMBINED",
            "LIGHTMAP_SHADOW_MIXING",
            "SHADOWS_SHADOWMASK",
        ],
        "nodynlightmap" => &["DYNAMICLIGHTMAP_ON"],
        "nodirlightmap" => &["DIRLIGHTMAP_COMBINED"],
        "noshadowmask" => &["SHADOWS_SHADOWMASK", "LIGHTMAP_SHADOW_MIXING"],
        "novertexlight" => &["VERTEXLIGHT_ON"],
        _ => return None,
    })
}

fn whole_builtin_set(name: &str, stage: KwStage) -> Result<(Vec<String>, Dimension), String> {
    const FWDBASE: [&str; 8] = [
        "DIRECTIONAL",
        "LIGHTPROBE_SH",
        "SHADOWS_SHADOWMASK",
        "DYNAMICLIGHTMAP_ON",
        "LIGHTMAP_ON",
        "LIGHTMAP_SHADOW_MIXING",
        "DIRLIGHTMAP_COMBINED",
        "SHADOWS_SCREEN",
    ];
    Ok(match name {
        "multi_compile_particles" => (
            words(&["SOFTPARTICLES_ON"]),
            combos(&[&[], &["SOFTPARTICLES_ON"]]),
        ),
        "multi_compile_fog" => (words(&["FOG_LINEAR", "FOG_EXP", "FOG_EXP2"]), vec![vec![]]),
        "multi_compile_instancing" => (words(&["INSTANCING_ON"]), vec![vec![]]),
        "multi_compile_fwdbase" => {
            let base: &[&[&str]] = &[
                &["DIRECTIONAL"],
                &["DIRECTIONAL", "LIGHTPROBE_SH"],
                &["DIRECTIONAL", "SHADOWS_SCREEN"],
                &["DIRECTIONAL", "LIGHTPROBE_SH", "SHADOWS_SCREEN"],
            ];
            let mut declared = words(&FWDBASE);
            let mut options = combos(base);
            // VERTEXLIGHT_ON only exists before the fragment program.
            if stage != KwStage::Fragment {
                declared.push("VERTEXLIGHT_ON".into());
                options.extend(base.iter().map(|c| {
                    let mut c = words(c);
                    c.push("VERTEXLIGHT_ON".into());
                    c
                }));
            }
            (declared, options)
        }
        // [uncertain] declaration order of the keywords Ref/Keywords had already seen
        // (DIRECTIONAL, SHADOWS_SCREEN, SHADOWS_SHADOWMASK, LIGHTMAP_SHADOW_MIXING).
        "multi_compile_fwdadd_fullshadows" => (
            words(&[
                "POINT",
                "DIRECTIONAL",
                "SPOT",
                "POINT_COOKIE",
                "DIRECTIONAL_COOKIE",
                "SHADOWS_DEPTH",
                "SHADOWS_SOFT",
                "SHADOWS_SCREEN",
                "SHADOWS_CUBE",
                "SHADOWS_SHADOWMASK",
                "LIGHTMAP_SHADOW_MIXING",
            ]),
            combos(&[
                &["POINT"],
                &["DIRECTIONAL"],
                &["SPOT"],
                &["POINT_COOKIE"],
                &["DIRECTIONAL_COOKIE"],
                &["SPOT", "SHADOWS_DEPTH"],
                &["SPOT", "SHADOWS_DEPTH", "SHADOWS_SOFT"],
                &["DIRECTIONAL", "SHADOWS_SCREEN"],
                &["SHADOWS_SCREEN", "DIRECTIONAL_COOKIE"],
                &["POINT", "SHADOWS_CUBE"],
                &["POINT", "SHADOWS_SOFT", "SHADOWS_CUBE"],
                &["POINT_COOKIE", "SHADOWS_CUBE"],
                &["POINT_COOKIE", "SHADOWS_SOFT", "SHADOWS_CUBE"],
            ]),
        ),
        // [uncertain] declaration order of the keywords other sets declared first.
        "multi_compile_prepassfinal" => (
            words(&[
                "LIGHTPROBE_SH",
                "SHADOWS_SHADOWMASK",
                "DYNAMICLIGHTMAP_ON",
                "LIGHTMAP_ON",
                "DIRLIGHTMAP_COMBINED",
                "UNITY_HDR_ON",
            ]),
            combos(&[
                &[],
                &["LIGHTPROBE_SH"],
                &["UNITY_HDR_ON"],
                &["LIGHTPROBE_SH", "UNITY_HDR_ON"],
            ]),
        ),
        // Ref/SurfaceLambert.
        "multi_compile_fwdadd" => {
            let lights = [
                "POINT",
                "DIRECTIONAL",
                "SPOT",
                "POINT_COOKIE",
                "DIRECTIONAL_COOKIE",
            ];
            (
                words(&lights),
                lights.iter().map(|l| vec![l.to_string()]).collect(),
            )
        }
        // Ref/SurfaceAlpha. [uncertain] why the vertex program has no `DIRECTIONAL
        // VERTEXLIGHT_ON` variant (fwdbase has one).
        "multi_compile_fwdbasealpha" => {
            let mut declared = words(&[
                "DIRECTIONAL",
                "LIGHTPROBE_SH",
                "DYNAMICLIGHTMAP_ON",
                "LIGHTMAP_ON",
                "LIGHTMAP_SHADOW_MIXING",
                "DIRLIGHTMAP_COMBINED",
            ]);
            let mut options = combos(&[&["DIRECTIONAL"], &["DIRECTIONAL", "LIGHTPROBE_SH"]]);
            if stage != KwStage::Fragment {
                declared.push("VERTEXLIGHT_ON".into());
                options.push(words(&["DIRECTIONAL", "LIGHTPROBE_SH", "VERTEXLIGHT_ON"]));
            }
            (declared, options)
        }
        "multi_compile_shadowcaster" => (
            words(&["SHADOWS_DEPTH", "SHADOWS_CUBE"]),
            combos(&[&["SHADOWS_DEPTH"], &["SHADOWS_CUBE"]]),
        ),
        // Unity's screen-space shadow collector (never in an avatar bundle).
        "multi_compile_shadowcollector" => (
            words(&["SHADOWS_SPLIT_SPHERES", "SHADOWS_SINGLE_CASCADE"]),
            combos(&[
                &[],
                &["SHADOWS_SPLIT_SPHERES"],
                &["SHADOWS_SINGLE_CASCADE"],
                &["SHADOWS_SPLIT_SPHERES", "SHADOWS_SINGLE_CASCADE"],
            ]),
        ),
        n => return Err(format!("#pragma {n} not supported yet")),
    })
}

/// Processing order of a pass's sets within one stage, which is the order keywords enter the
/// table and the order of variant dimensions (first = outermost): stage-specific sets, then
/// global `multi_compile` sets (`multi_compile_fog`/`_instancing` count as those), then
/// `shader_feature` and `_local` sets, then built-in lighting sets; declaration order within
/// each group. [uncertain] fits the Ref/Keywords, Ref/KeywordsMix and Standard fixtures.
fn order_key(
    stage_specific: bool,
    global_multi_compile: bool,
    lighting: bool,
    position: usize,
) -> (u8, usize) {
    let group = if stage_specific {
        0
    } else if lighting {
        3
    } else if global_multi_compile {
        1
    } else {
        2
    };
    (group, position)
}

fn user_set(set: &KeywordSet, stage: KwStage) -> Result<Option<StageSet>, String> {
    if let Some(s) = &set.stage
        && s != stage.suffix()
    {
        return Ok(None);
    }
    let declared: Vec<String> = set
        .keywords
        .iter()
        .filter(|k| !k.is_empty())
        .cloned()
        .collect();
    let order = order_key(
        set.stage.is_some(),
        set.kind == SetKind::MultiCompile && !set.local,
        false,
        set.position,
    );
    let flags = if set.local { LOCAL } else { 0 };
    Ok(Some(match set.kind {
        SetKind::MultiCompile => StageSet {
            declared,
            flags,
            options: Some(
                set.keywords
                    .iter()
                    .map(|k| {
                        if k.is_empty() {
                            vec![]
                        } else {
                            vec![k.clone()]
                        }
                    })
                    .collect(),
            ),
            feature: None,
            lighting: false,
            order,
        },
        SetKind::ShaderFeature => StageSet {
            declared,
            flags,
            options: None,
            feature: Some(set.keywords.clone()),
            lighting: false,
            order,
        },
        SetKind::DynamicBranch => StageSet {
            declared,
            flags: flags | DYNAMIC,
            options: None,
            feature: None,
            lighting: false,
            order,
        },
    }))
}

/// One compiled variant of a stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    /// Keywords enabled, in variant-dimension order (compiler defines).
    pub keywords: Vec<String>,
    /// Keyword indices, ascending (`m_KeywordIndices`).
    pub indices: Vec<usize>,
}

impl Variant {
    /// Keywords as the blob's program entry stores them: byte-wise sorted.
    pub fn blob_keywords(&self) -> Vec<String> {
        let mut k = self.keywords.clone();
        k.sort();
        k
    }
}

/// A stage's variants and keyword state mask.
#[derive(Debug, Clone)]
pub struct StageVariants {
    /// Variants in Unity's order.
    pub variants: Vec<Variant>,
    /// `m_SerializedKeywordStateMask`: indices of every keyword the stage declares, ascending.
    pub mask: Vec<usize>,
    /// `dynamic_branch` keywords, in declaration order.
    pub dynamic: Vec<String>,
}

/// Enumerates a stage's variants. `materials` lists the keywords each material using the
/// shader enables; `shader_feature` keywords are compiled only in those combinations, plus the
/// all-default one.
pub fn stage_variants(
    pragmas: &Pragmas,
    stage: KwStage,
    materials: &[Vec<String>],
    table: &mut KeywordTable,
) -> Result<StageVariants, String> {
    let mut sets = Vec::new();
    for s in &pragmas.keyword_sets {
        if let Some(s) = user_set(s, stage)? {
            sets.push(s);
        }
    }
    for b in &pragmas.builtin_sets {
        let (declared, options) = builtin_set(b, stage)?;
        let lighting = !matches!(
            b.name.as_str(),
            "multi_compile_fog" | "multi_compile_instancing"
        );
        sets.push(StageSet {
            declared,
            flags: 0,
            options: Some(options),
            feature: None,
            lighting,
            order: order_key(false, true, lighting, b.position),
        });
    }
    sets.sort_by_key(|s| s.order);
    // `skip_variants`: the keywords leave the stage entirely (state mask included), and so do
    // the variants using them.
    for s in &mut sets {
        s.declared.retain(|k| !pragmas.skip_variants.contains(k));
        if let Some(options) = &mut s.options {
            options.retain(|o| !o.iter().any(|k| pragmas.skip_variants.contains(k)));
        }
        if let Some(feature) = &mut s.feature {
            feature.retain(|k| !pragmas.skip_variants.contains(k));
        }
    }

    let mut mask: Vec<usize> = (0..STEREO_KEYWORDS.len()).collect();
    for s in &sets {
        for k in &s.declared {
            mask.push(table.index(k, s.flags));
        }
    }
    mask.sort_unstable();
    mask.dedup();

    // Outer dimensions: user `multi_compile` sets, an ordinary odometer.
    let outer: Vec<Dimension> = sets
        .iter()
        .filter(|s| !s.lighting)
        .filter_map(|s| s.options.clone())
        .collect();
    // Inner block: built-in lighting sets plus the material `shader_feature` combinations
    // ([materials..., default]), walked as a counter that starts at the all-default state and
    // wraps around to it. Unity's order in Ref/KeywordsMix; reduces to plain order without
    // features or without lighting sets.
    let mut inner: Vec<Dimension> = sets
        .iter()
        .filter(|s| s.lighting)
        .filter_map(|s| s.options.clone())
        .collect();
    let mut inner_start = vec![0; inner.len()];
    let features: Vec<&Vec<String>> = sets.iter().filter_map(|s| s.feature.as_ref()).collect();
    if !features.is_empty() {
        // Per material: each set's enabled keyword, else its first one.
        let combo = |enabled: &[String]| -> Vec<String> {
            features
                .iter()
                .filter_map(|set| {
                    set.iter()
                        .find(|k| !k.is_empty() && enabled.contains(k))
                        .or(set.first())
                        .filter(|k| !k.is_empty())
                        .cloned()
                })
                .collect()
        };
        let default = combo(&[]);
        let mut dim: Dimension = Vec::new();
        for m in materials {
            let c = combo(m);
            if c != default && !dim.contains(&c) {
                dim.push(c);
            }
        }
        dim.push(default);
        inner_start.push(dim.len() - 1);
        inner.push(dim);
    }
    let stereo: Dimension = STEREO_OPTIONS.iter().map(|o| words(o)).collect();

    let mut variants = Vec::new();
    let outer_states = odometer(&outer, &vec![0; outer.len()]);
    let inner_states = odometer(&inner, &inner_start);
    for o in &outer_states {
        for i in &inner_states {
            for st in &stereo {
                let keywords: Vec<String> = outer
                    .iter()
                    .zip(o)
                    .chain(inner.iter().zip(i))
                    .flat_map(|(d, &x)| d[x].iter().cloned())
                    .chain(st.iter().cloned())
                    .collect();
                let mut indices: Vec<usize> = keywords
                    .iter()
                    .map(|k| table.find(k).expect("declared keyword"))
                    .collect();
                indices.sort_unstable();
                variants.push(Variant { keywords, indices });
            }
        }
    }
    let mut dynamic: Vec<String> = Vec::new();
    let is_dynamic = |s: &&StageSet| s.flags & DYNAMIC != 0;
    let in_variants: Vec<&String> = (sets.iter().filter(|s| !is_dynamic(s)))
        .flat_map(|s| &s.declared)
        .collect();
    for k in sets.iter().filter(is_dynamic).flat_map(|s| &s.declared) {
        if !dynamic.contains(k) && !in_variants.contains(&k) {
            dynamic.push(k.clone());
        }
    }
    Ok(StageVariants {
        variants,
        mask,
        dynamic,
    })
}

/// Every state of a counter over `dims` (last digit fastest), starting at `start` and
/// wrapping around until it is back there.
fn odometer(dims: &[Dimension], start: &[usize]) -> Vec<Vec<usize>> {
    let mut states = Vec::new();
    let mut at = start.to_vec();
    loop {
        states.push(at.clone());
        for d in (0..dims.len()).rev() {
            at[d] += 1;
            if at[d] < dims[d].len() {
                break;
            }
            at[d] = 0;
        }
        if at == start {
            return states;
        }
    }
}

/// The `#pragma target` (×10) a variant is compiled at: screen-space and soft shadow variants
/// are raised to 3.0 (Ref/Keywords: their code and `m_ShaderRequirements` match target 3.0), and
/// stereo instancing variants to 3.5 (Ref/SurfaceNoTarget: compiled with `SHADER_TARGET` 35,
/// `m_ShaderRequirements` 4075).
pub fn variant_target(target: u32, keywords: &[String]) -> u32 {
    let mut t = target;
    if keywords
        .iter()
        .any(|k| k == "SHADOWS_SCREEN" || k == "SHADOWS_SOFT")
    {
        t = t.max(30);
    }
    if keywords.iter().any(|k| k == "STEREO_INSTANCING_ON") {
        t = t.max(35);
    }
    t
}

/// Whether the pass's built-in sets make Unity tag it `SHADOWSUPPORT=true` (Ref/KeywordsMix:
/// a ForwardBase pass gets it without any ShadowCaster pass in the subshader).
pub fn shadow_support(pragmas: &Pragmas) -> bool {
    pragmas.builtin_sets.iter().any(|b| {
        matches!(
            b.name.as_str(),
            "multi_compile_fwdbase"
                | "multi_compile_fwdadd_fullshadows"
                | "multi_compile_shadowcaster"
        ) && !b.options.iter().any(|o| o == "noshadow")
    })
}

/// Whether the pass has an instancing variant declared (`m_HasInstancingVariant`).
pub fn has_instancing(pragmas: &Pragmas) -> bool {
    pragmas
        .builtin_sets
        .iter()
        .any(|b| b.name == "multi_compile_instancing")
        && !pragmas.skip_variants.iter().any(|k| k == "INSTANCING_ON")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &StageVariants, t: &KeywordTable) -> Vec<String> {
        v.variants
            .iter()
            .map(|v| {
                v.indices
                    .iter()
                    .map(|&i| t.names[i].as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    /// Ref/Dynamic as Unity built it.
    #[test]
    fn dynamic_branches_make_no_variants() {
        let p = shaderlab::pragmas::parse(
            "#pragma multi_compile _ KW_A\n#pragma dynamic_branch _ FOG_LINEAR\n#pragma dynamic_branch _ FOG_EXP\n#pragma dynamic_branch_local LOC_X LOC_Y\n",
            &[],
        );
        let mut t = KeywordTable::default();
        let v = stage_variants(&p, KwStage::Fragment, &[], &mut t).unwrap();
        assert_eq!(v.variants.len(), 2 * STEREO_OPTIONS.len());
        assert_eq!(
            t.names[4..],
            ["KW_A", "FOG_LINEAR", "FOG_EXP", "LOC_X", "LOC_Y"]
        );
        assert_eq!(t.flags, [0, 0, 0, 0, 0, 2, 2, 3, 3]);
        assert_eq!(v.mask, [0, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(v.dynamic, ["FOG_LINEAR", "FOG_EXP", "LOC_X", "LOC_Y"]);
    }

    #[test]
    fn multi_compile_outer_to_inner_then_features_then_stereo() {
        let p = shaderlab::pragmas::parse(
            "#pragma multi_compile _ A B\n#pragma shader_feature F\n#pragma multi_compile_vertex _ V\n",
            &[],
        );
        let mut t = KeywordTable::default();
        let v = stage_variants(&p, KwStage::Vertex, &[vec!["F".into()]], &mut t).unwrap();
        assert_eq!(&t.names[4..], ["V", "A", "B", "F"]);
        assert_eq!(v.variants.len(), 2 * 3 * 2 * 3);
        let n = names(&v, &t);
        assert_eq!(
            n[..7],
            [
                "",
                "STEREO_INSTANCING_ON",
                "UNITY_SINGLE_PASS_STEREO",
                "F",
                "STEREO_INSTANCING_ON F",
                "UNITY_SINGLE_PASS_STEREO F",
                "A"
            ]
        );
        assert_eq!(n[18], "V");
        assert_eq!(v.mask, [0, 1, 2, 3, 4, 5, 6, 7]);
        let f = stage_variants(&p, KwStage::Fragment, &[], &mut t).unwrap();
        assert_eq!(f.variants.len(), 3 * 3);
        assert_eq!(f.mask, [0, 1, 2, 3, 5, 6, 7]);
    }
}
