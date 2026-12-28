//! Editor settings, kept in `%APPDATA%\Unbound\settings.json`.

use std::path::{Path, PathBuf};

use avatar::tools::OptimizeFor;
use renderer::preview;
use serde_json::{Value, json};

#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// Recently opened packages, newest first.
    pub recent: Vec<PathBuf>,
    /// Unity built-in shaders folder.
    pub builtin_shaders: Option<PathBuf>,
    /// Where compiled shaders are cached.
    pub cache_dir: Option<PathBuf>,
    /// Where the user keeps tools for Unity to run on builds.
    pub tool_folders: Vec<PathBuf>,
    /// Run them for the 3D preview too.
    pub tools_in_preview: bool,
    /// See [`avatar::bundle::BuildOptions::optimize`].
    pub optimize: Option<OptimizeFor>,
    /// Only look for a newer Unbound when asked.
    pub no_update_check: bool,
    /// Light theme.
    pub light: bool,
    /// The 3D preview's graphics backend.
    pub backend: renderer::backend::BackendKind,
    /// Draw a simplified preview while the camera moves.
    pub simplify_moving: bool,
    /// The docking layouts, as [`crate::dock::save`] writes them.
    pub workspaces: Value,
    /// The pins of other avatars, as [`crate::dock::Pins::save`] writes them.
    pub pins: Value,
}

impl Settings {
    pub fn load() -> Self {
        let Some(v) = preview::settings_file()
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
            tool_folders: preview::tool_folders(&v),
            optimize: optimize_for(&v["optimize"]),
            no_update_check: v
                .get("no_update_check")
                .and_then(Value::as_bool)
                .unwrap_or_default(),
            tools_in_preview: v
                .get("tools_in_preview")
                .and_then(Value::as_bool)
                .unwrap_or(false),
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
            workspaces: v["workspaces"].clone(),
            pins: v["pins"].clone(),
        }
    }

    pub fn save(&self) {
        let Some(f) = preview::settings_file() else {
            return;
        };
        let s = |p: &Option<PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
        let v = json!({
            "recent": self.recent.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
            "builtin_shaders": s(&self.builtin_shaders),
            "cache_dir": s(&self.cache_dir),
            "tools_in_preview": self.tools_in_preview,
            "optimize": self.optimize,
            "no_update_check": self.no_update_check,
            "tool_folders": self.tool_folders.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
            "light": self.light,
            "backend": self.backend.name(),
            "simplify_moving": self.simplify_moving,
            "workspaces": self.workspaces,
            "pins": self.pins,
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

    /// The built-in shaders folder: the setting's if it has them, or the first that
    /// [`preview::builtin_shaders`] finds.
    pub fn builtin_shaders(&self) -> Option<PathBuf> {
        preview::builtin_shaders(self.builtin_shaders.as_deref())
    }

    /// The cache folder: the setting, or [`preview::cache_dir`]'s default.
    pub fn cache_dir(&self) -> PathBuf {
        preview::cache_dir(self.cache_dir.as_deref())
    }
}

/// Up to 0.0.5 this was `true` or `false`, and `true` did what [`OptimizeFor::Rendering`] does.
fn optimize_for(saved: &Value) -> Option<OptimizeFor> {
    match saved {
        Value::Bool(is_on) => is_on.then_some(OptimizeFor::Rendering),
        saved => serde_json::from_value(saved.clone()).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optimize_is_read_as_saved_now_and_up_to_0_0_5() {
        for goal in [None, Some(OptimizeFor::Rendering), Some(OptimizeFor::Size)] {
            assert_eq!(optimize_for(&json!(goal)), goal);
        }
        assert_eq!(optimize_for(&json!(true)), Some(OptimizeFor::Rendering));
        assert_eq!(optimize_for(&json!(false)), None);
    }
}
