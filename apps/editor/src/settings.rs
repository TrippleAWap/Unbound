//! Editor settings, kept in `%APPDATA%\Unbound\settings.json`.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// Unity's "Built-in shaders" download for the target version (the user's own copy: we
/// don't ship Unity files). Its `CGIncludes` are what every material shader includes.
pub const BUILTIN_SHADERS_DIR: &str = "builtin_shaders-2022.3.22f1";

#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// Recently opened packages, newest first.
    pub recent: Vec<PathBuf>,
    /// Unity built-in shaders folder.
    pub builtin_shaders: Option<PathBuf>,
    /// Where compiled shaders are cached.
    pub cache_dir: Option<PathBuf>,
    /// Light theme.
    pub light: bool,
    /// The 3D preview's graphics backend.
    pub backend: renderer::backend::BackendKind,
    /// Draw a simplified preview while the camera moves.
    pub simplify_moving: bool,
}

fn file() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("APPDATA")?)
            .join("Unbound")
            .join("settings.json"),
    )
}

impl Settings {
    pub fn load() -> Self {
        let Some(v) = file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        else {
            return Settings::default();
        };
        let path = |k: &str| v.get(k).and_then(Value::as_str).map(PathBuf::from);
        Settings {
            recent: v
                .get("recent")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(PathBuf::from))
                        .collect()
                })
                .unwrap_or_default(),
            builtin_shaders: path("builtin_shaders"),
            cache_dir: path("cache_dir"),
            light: v.get("light").and_then(Value::as_bool).unwrap_or(false),
            backend: v
                .get("backend")
                .and_then(Value::as_str)
                .and_then(renderer::backend::BackendKind::parse)
                .unwrap_or_default(),
            simplify_moving: v
                .get("simplify_moving")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }

    pub fn save(&self) {
        let Some(f) = file() else { return };
        let s = |p: &Option<PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
        let v = json!({
            "recent": self.recent.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
            "builtin_shaders": s(&self.builtin_shaders),
            "cache_dir": s(&self.cache_dir),
            "light": self.light,
            "backend": self.backend.name(),
            "simplify_moving": self.simplify_moving,
        });
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, serde_json::to_vec_pretty(&v).unwrap_or_default());
    }

    pub fn add_recent(&mut self, p: &Path) {
        self.recent.retain(|r| r != p);
        self.recent.insert(0, p.to_path_buf());
        self.recent.truncate(12);
    }

    /// The built-in shaders folder: the setting, `UNBOUND_BUILTIN_SHADERS`, or (in a checkout of
    /// this repository) `fixtures/large/` above the working directory or the executable.
    pub fn builtin_shaders(&self) -> Option<PathBuf> {
        if let Some(p) = &self.builtin_shaders {
            return Some(p.clone());
        }
        if let Some(p) = std::env::var_os("UNBOUND_BUILTIN_SHADERS") {
            return Some(p.into());
        }
        let starts = [std::env::current_dir().ok(), std::env::current_exe().ok()];
        starts
            .into_iter()
            .flatten()
            .flat_map(|s| s.ancestors().map(Path::to_path_buf).collect::<Vec<_>>())
            .map(|a| a.join("fixtures").join("large").join(BUILTIN_SHADERS_DIR))
            .find(|p| p.join("CGIncludes").is_dir())
    }

    /// The cache folder: the setting, `UNBOUND_CACHE`, or `%LOCALAPPDATA%\Unbound\cache`.
    pub fn cache_dir(&self) -> PathBuf {
        if let Some(p) = &self.cache_dir {
            return p.clone();
        }
        if let Some(p) = std::env::var_os("UNBOUND_CACHE") {
            return p.into();
        }
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Unbound")
            .join("cache")
    }
}
