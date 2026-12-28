//! What a front end (the editor, the MCP server) needs to show an avatar: where shader sources
//! and caches are, the avatar's scene, and its animator controllers running on parameters.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use import::avatar::Avatar;
use import::clip::Clip;
use import::controller::{AvatarMask, Controller, Descriptor, ExpressionParameter};
use import::pack_source::ShaderDirs;
use import::project::Project;
use shader_compiler::unity::Environment;

use crate::animate::{AnimState, Bindings, material_values};
use crate::animator::{Animator, PlayableSource, clip_guids, layer_type_name};
use crate::assets::ShaderFiles;
use crate::backend::Device;
use crate::scene::{CameraTarget, Scene, SceneOptions};
use crate::shaders::ShaderCompiler;

/// Unity's "Built-in shaders" download for the target version (the user's own copy: we
/// don't ship Unity files). Its `CGIncludes` are what every material shader includes.
pub const BUILTIN_SHADERS_DIR: &str = "builtin_shaders-2022.3.22f1";

/// Unity's shader sources and the cache folder.
#[derive(Debug, Clone)]
pub struct Folders {
    pub builtin_shaders: PathBuf,
    pub cache: PathBuf,
    /// Where the user keeps tools for Unity to run on builds.
    pub tools: Vec<PathBuf>,
}

/// The editor's settings file, `%APPDATA%\Unbound\settings.json`.
pub fn settings_file() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?);
    Some(dir.join("Unbound").join("settings.json"))
}

/// The first folder that has the built-in shaders: the one set, `UNBOUND_BUILTIN_SHADERS`,
/// [`installed_builtin_shaders`], or (in a checkout of this repository) `fixtures/large/` above
/// the working directory or the executable.
pub fn builtin_shaders(set: Option<&Path>) -> Option<PathBuf> {
    let variable = std::env::var_os("UNBOUND_BUILTIN_SHADERS").map(PathBuf::from);
    let installed = Some(installed_builtin_shaders());
    let in_checkout = [std::env::current_dir().ok(), std::env::current_exe().ok()]
        .into_iter()
        .flatten()
        .flat_map(|s| s.ancestors().map(Path::to_path_buf).collect::<Vec<_>>())
        .map(|a| a.join("fixtures").join("large").join(BUILTIN_SHADERS_DIR));
    [set.map(Path::to_path_buf), variable, installed]
        .into_iter()
        .flatten()
        .chain(in_checkout)
        .find(|p| has_builtin_shaders(p))
}

/// Where the editor puts the built-in shaders it downloads.
pub fn installed_builtin_shaders() -> PathBuf {
    local_data().join(BUILTIN_SHADERS_DIR)
}

pub fn has_builtin_shaders(folder: &Path) -> bool {
    folder.join("CGIncludes").join("UnityCG.cginc").is_file()
}

/// The folders of tools in the settings.
pub fn tool_folders(settings: &serde_json::Value) -> Vec<PathBuf> {
    let folders = settings["tool_folders"].as_array();
    let folders = folders.into_iter().flatten();
    folders
        .filter_map(|f| f.as_str().map(PathBuf::from))
        .collect()
}

/// The cache folder: the one set, `UNBOUND_CACHE`, or `%LOCALAPPDATA%\Unbound\cache`.
pub fn cache_dir(set: Option<&Path>) -> PathBuf {
    if let Some(p) = set {
        return p.to_path_buf();
    }
    if let Some(p) = std::env::var_os("UNBOUND_CACHE") {
        return p.into();
    }
    local_data().join("cache")
}

/// `%LOCALAPPDATA%\Unbound`.
fn local_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Unbound")
}

impl Folders {
    /// The folders the editor uses, from its settings.
    pub fn from_settings() -> Result<Folders, String> {
        let v: serde_json::Value = settings_file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let path = |k: &str| v[k].as_str().map(PathBuf::from);
        Ok(Folders {
            builtin_shaders: builtin_shaders(path("builtin_shaders").as_deref()).ok_or(
                "Unity's built-in shaders are missing: press Download under Folders in Unbound's Settings, or set UNBOUND_BUILTIN_SHADERS to their folder",
            )?,
            cache: cache_dir(path("cache_dir").as_deref()),
            tools: tool_folders(&v),
        })
    }

    /// Converted meshes ([`import::avatar::load_cached`]).
    pub fn meshes(&self) -> PathBuf {
        self.cache.join("meshes")
    }

    /// Compiled tools.
    pub fn compiled_tools(&self) -> PathBuf {
        self.cache.join("tools")
    }

    /// Indexes of the packages opened ([`Project::open_indexed`]).
    pub fn packages(&self) -> PathBuf {
        self.cache.join("packages")
    }

    /// Where shaders are built from, once a [`Self::scene`] wrote the package's sources there.
    pub fn shaders(&self, project: &Project) -> ShaderDirs {
        ShaderDirs::new(
            project,
            self.shader_sources(),
            self.builtin_shaders.join("CGIncludes"),
            // [`ShaderCompiler`] keeps its per-variant cache here.
            Some(self.cache.join("shader-cache").join("variants")),
        )
    }

    fn shader_sources(&self) -> PathBuf {
        self.cache.join("renderer-project")
    }

    /// Writes the package's shader sources where [`Self::shaders`] points.
    pub fn write_shaders(&self, project: &Project) -> Result<ShaderFiles, String> {
        std::fs::create_dir_all(&self.cache)
            .map_err(|e| format!("{}: {e}", self.cache.display()))?;
        ShaderFiles::new(project, &self.shader_sources(), &self.builtin_shaders)
    }

    /// Compiles the avatar's materials and uploads it, at rest.
    pub fn scene(&self, device: &Device, av: &Avatar, project: &Project) -> Result<Scene, String> {
        let mut files = self.write_shaders(project)?;
        let compiler = ShaderCompiler {
            env: Environment {
                cg_includes: self.builtin_shaders.join("CGIncludes"),
                project_root: Some(files.project_root.clone()),
                linear: true,
            },
            cache_dir: self.cache.join("shader-cache"),
        };
        let mut scene = Scene::new(
            device,
            av,
            project,
            &mut files,
            &compiler,
            &SceneOptions {
                // A quarter to an eighth of the GPU memory, as Unity's default PC import.
                compress_textures: true,
                texture_cache: Some(self.cache.join("textures")),
                camera: CameraTarget {
                    // The most that every graphics card can do.
                    msaa: 4,
                    ..CameraTarget::default()
                },
                ..SceneOptions::default()
            },
        )?;
        scene.update(av, &AnimState::rest(av));
        Ok(scene)
    }
}

/// Clips already converted, for loading a [`Player`] again after an edit: a big avatar has a
/// thousand, some of them minutes of dancing.
#[derive(Clone, Default)]
pub struct Clips(HashMap<String, (import::unitypackage::Bytes, Arc<Clip>)>);

impl Clips {
    /// The clips by GUID, converting those not seen yet. Missing ones are VRChat's proxy
    /// animations or lost references: nothing to play.
    fn load(&mut self, project: &Project, guids: HashSet<String>) -> HashMap<String, Arc<Clip>> {
        let data = |g: &str| project.assets.get(g).and_then(|a| a.data.clone());
        let new: Vec<&String> = guids
            .iter()
            .filter(|g| match (self.0.get(*g), data(g)) {
                (Some((had, _)), Some(now)) => !Arc::ptr_eq(had, &now),
                (_, now) => now.is_some(),
            })
            .collect();
        let next = AtomicUsize::new(0);
        let threads = builder::work::threads().min(new.len());
        let loaded: Vec<(String, Arc<Clip>)> = std::thread::scope(|s| {
            let work = || {
                // Copies share the assets.
                let mut project = project.clone();
                let mut out = Vec::new();
                while let Some(g) = new.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Ok(c) = Clip::load(&mut project, g) {
                        out.push((g.to_string(), Arc::new(c)));
                    }
                }
                out
            };
            let running: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
            let done = running.into_iter();
            done.flat_map(|t| t.join().expect("clip loader")).collect()
        });
        for (g, c) in loaded {
            if let Some(d) = data(&g) {
                self.0.insert(g, (d, c));
            }
        }
        guids
            .into_iter()
            .filter_map(|g| self.0.get(&g).map(|(_, c)| (g.clone(), c.clone())))
            .collect()
    }
}

/// An avatar's playable layers running.
pub struct Player {
    bindings: Bindings,
    animator: Animator,
    /// What the bindings were resolved for: node and renderer counts.
    shape: (usize, usize),
    pub warnings: Vec<String>,
}

impl Player {
    /// Loads the descriptor's controllers with their clips. VRChat's own default controllers
    /// (layers without one) are not available and don't run.
    pub fn load(
        project: &mut Project,
        av: &Avatar,
        descriptor: &Descriptor,
        parameters: &[ExpressionParameter],
        clips: &mut Clips,
    ) -> Player {
        let mut warnings = Vec::new();
        let mut bindings = Bindings::new(av);
        if let Some(g) = &av.animator_avatar
            && let Ok(h) = import::humanoid::Humanoid::load(project, g)
        {
            bindings.set_humanoid(av, &h);
        }
        let mut sources = Vec::new();
        for l in &descriptor.layers {
            // Sitting, TPose and IKPose run only in special situations.
            let (Some(g), true) = (&l.controller, l.ty <= 5) else {
                continue;
            };
            let controller = match Controller::load(project, g) {
                Ok(c) => c,
                Err(e) => {
                    warnings.push(format!("{} controller: {e}", layer_type_name(l.ty)));
                    continue;
                }
            };
            let mask =
                |m: &Option<String>| m.as_ref().and_then(|m| AvatarMask::load(project, m).ok());
            let layer_masks = controller.layers.iter().map(|c| mask(&c.mask)).collect();
            sources.push(PlayableSource {
                ty: l.ty,
                mask: mask(&l.mask),
                layer_masks,
                controller,
            });
        }
        sources.sort_by_key(|s| s.ty);
        let clips = clips.load(project, clip_guids(&sources));
        let values: Vec<(String, f32)> = parameters
            .iter()
            .map(|p| (p.name.clone(), p.default))
            .collect();
        let rest = AnimState {
            material_props: material_values(av),
            ..AnimState::rest(av)
        };
        let animator = Animator::new(&bindings, &rest, sources, clips, &values);
        Player {
            bindings,
            animator,
            shape: (av.nodes.len(), av.renderers.len()),
            warnings,
        }
    }

    pub fn set(&mut self, parameter: &str, value: f32) {
        self.animator.set(parameter, value);
    }

    /// Advances by `dt` seconds. `None` when objects were added or removed since it loaded.
    pub fn step(&mut self, av: &Avatar, dt: f32) -> Option<AnimState> {
        (self.shape == (av.nodes.len(), av.renderers.len()))
            .then(|| self.animator.step(&self.bindings, &AnimState::rest(av), dt))
    }

    /// Current state per layer: (playable, layer, state).
    pub fn states(&self) -> Vec<(&'static str, String, String)> {
        self.animator
            .current_states()
            .into_iter()
            .map(|(ty, layer, state)| (layer_type_name(ty), layer, state))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_without_the_builtin_shaders_is_passed_over() {
        let folder = std::env::temp_dir().join(format!("unbound-builtin-{}", std::process::id()));
        let found = || builtin_shaders(Some(&folder));
        assert_ne!(found().as_ref(), Some(&folder), "it doesn't exist");

        let includes = folder.join("CGIncludes");
        std::fs::create_dir_all(&includes).unwrap();
        assert_ne!(found().as_ref(), Some(&folder), "it is empty");

        std::fs::write(includes.join("UnityCG.cginc"), "").unwrap();
        assert_eq!(found().as_ref(), Some(&folder));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
