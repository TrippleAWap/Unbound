//! The recipe file: an avatar's edits, saved beside its package and replayed when it opens.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{Op, Session};

const VERSION: u64 = 1;

/// Where a package's edits are kept: `Avatar.unitypackage` → `Avatar.unbound.json`.
fn path_for(package: &Path) -> PathBuf {
    package.with_extension("unbound.json")
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// The edits per prefab in a recipe file.
fn parse(bytes: &[u8]) -> Result<Map<String, Value>, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if v["version"].as_u64() != Some(VERSION) {
        return Err("made by another version of Unbound".into());
    }
    match &v["prefabs"] {
        Value::Object(m) => Ok(m.clone()),
        _ => Err("no prefabs".into()),
    }
}

impl Session {
    pub fn recipe_path(&self) -> PathBuf {
        path_for(self.package())
    }

    /// Replays the saved edits of this package's recipe file, if there is one. Returns what
    /// could not be replayed: those edits are left out (and lost with the next save).
    pub fn load_recipe(&mut self) -> Result<Vec<String>, String> {
        let path = self.recipe_path();
        let Some(bytes) = read(&path)? else {
            return Ok(Vec::new());
        };
        let prefabs = parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        self.recipe_seen = Some(bytes);
        let mut warnings = Vec::new();
        let mut saved = Vec::new();
        let ops = prefabs.get(self.prefab()).and_then(Value::as_array);
        for (i, v) in ops.into_iter().flatten().enumerate() {
            let r = match Op::deserialize(v) {
                Ok(op) => {
                    saved.push(Arc::new(op.clone()));
                    self.apply(op).map(|_| ())
                }
                Err(e) => Err(e.to_string()),
            };
            if let Err(e) = r {
                warnings.push(format!("saved edit {}: {e}", i + 1));
            }
        }
        self.saved = saved;
        self.forget_history();
        self.take_changes();
        Ok(warnings)
    }

    /// Saves the edits. Refuses when the file changed since it was read (another editor or an
    /// MCP client saved in the meantime).
    pub fn save_recipe(&mut self) -> Result<PathBuf, String> {
        let path = self.recipe_path();
        let bad = |e: String| format!("{}: {e}", path.display());
        let now = read(&path)?;
        if now != self.recipe_seen {
            return Err(bad(
                "changed on disk since this avatar was opened; open it again to pick those edits up"
                    .into(),
            ));
        }
        let mut prefabs = match &now {
            Some(b) => parse(b).map_err(bad)?,
            None => Map::new(),
        };
        // Through text: `f32`s become the shortest decimals that read back the same.
        let ops: Vec<&Op> = self.ops.iter().map(Arc::as_ref).collect();
        let ops = serde_json::to_string(&ops)
            .and_then(|t| serde_json::from_str::<Value>(&t))
            .map_err(|e| e.to_string())?;
        prefabs.insert(self.prefab().to_string(), ops);
        let file = json!({ "version": VERSION, "prefabs": prefabs });
        let bytes = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, &bytes)
            .and_then(|()| std::fs::rename(&tmp, &path))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        self.recipe_seen = Some(bytes);
        self.saved = self.ops.clone();
        Ok(path)
    }
}
