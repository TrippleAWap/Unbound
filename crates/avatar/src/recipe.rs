//! The recipe file: an avatar's edits, saved beside its package and replayed when it opens.
//! Several programs may have the same avatar open (the editor and an MCP client): each picks up
//! what the others saved ([`Session::sync_recipe`]) and keeps its own unsaved edits.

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

/// A recipe file's contents.
#[derive(Default)]
struct Recipe {
    /// The edits per prefab.
    prefabs: Map<String, Value>,
    /// The avatar ID per prefab that its uploads go to.
    uploads: Map<String, Value>,
}

impl Recipe {
    fn parse(bytes: &[u8]) -> Result<Recipe, String> {
        let v: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if v["version"].as_u64() != Some(VERSION) {
            return Err("made by another version of Unbound".into());
        }
        Ok(Recipe {
            prefabs: v["prefabs"].as_object().ok_or("no prefabs")?.clone(),
            uploads: v["uploads"].as_object().cloned().unwrap_or_default(),
        })
    }

    fn write(&self, path: &Path) -> Result<Vec<u8>, String> {
        let mut file = json!({ "version": VERSION, "prefabs": self.prefabs });
        if !self.uploads.is_empty() {
            file["uploads"] = json!(self.uploads);
        }
        let bytes = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&tmp, &bytes)
            .and_then(|()| std::fs::rename(&tmp, path))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(bytes)
    }

    /// The edits of a prefab, and what is wrong with the ones left out.
    fn ops(&self, prefab: &str) -> (Vec<Arc<Op>>, Vec<String>) {
        let mut problems = Vec::new();
        let mut ops = Vec::new();
        let list = self.prefabs.get(prefab).and_then(Value::as_array);
        for (i, v) in list.into_iter().flatten().enumerate() {
            match Op::deserialize(v) {
                Ok(op) => ops.push(Arc::new(op)),
                Err(e) => problems.push(format!("saved edit {}: {e}", i + 1)),
            }
        }
        (ops, problems)
    }
}

fn shared(a: &[Arc<Op>], b: &[Arc<Op>]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

/// Edits that replace a whole list, and so undo what a toggle added to it.
fn replaces_lists(op: &Op) -> bool {
    matches!(op, Op::SetMenus { .. } | Op::SetParameters { .. })
}

/// Points an edit at the component IDs in `ids` (old, new).
fn renumber(op: &mut Op, ids: &[(i64, i64)]) {
    let new = |id: i64| ids.iter().find(|(old, _)| *old == id).map(|(_, new)| *new);
    fn walk(v: &mut Value, new: &dyn Fn(i64) -> Option<i64>) {
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    match v.as_i64().filter(|_| k == "component").and_then(new) {
                        Some(id) => *v = id.into(),
                        None => walk(v, new),
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|v| walk(v, new)),
            _ => {}
        }
    }
    match op {
        Op::SetField {
            component, value, ..
        } => {
            *component = new(*component).unwrap_or(*component);
            walk(value, &new);
        }
        Op::RemoveComponent { component } => *component = new(*component).unwrap_or(*component),
        Op::AddComponent { fields, .. } => fields.values_mut().for_each(|v| walk(v, &new)),
        _ => {}
    }
}

impl Session {
    pub fn recipe_path(&self) -> PathBuf {
        path_for(self.package())
    }

    /// Replays the saved edits of this package's recipe file, if there is one. Returns what
    /// could not be replayed: those edits are left out (and lost with the next save).
    pub fn load_recipe(&mut self) -> Result<Vec<String>, String> {
        let notes = self.sync_recipe()?;
        self.forget_history();
        self.take_changes();
        Ok(notes.unwrap_or_default())
    }

    /// Picks up edits saved by someone else since the recipe file was last read, under the
    /// unsaved ones here. `None` when the avatar stays as it was; otherwise what is worth
    /// knowing about the merge.
    pub fn sync_recipe(&mut self) -> Result<Option<Vec<String>>, String> {
        let path = self.recipe_path();
        let now = read(&path)?;
        if now == self.recipe_seen {
            return Ok(None);
        }
        let Some(bytes) = now else {
            // Deleted: nothing is saved any more, and nothing is lost here.
            self.recipe_seen = None;
            self.saved.clear();
            self.uploads_to = None;
            return Ok(None);
        };
        let recipe = Recipe::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        let id = recipe.uploads.get(self.prefab()).and_then(Value::as_str);
        self.uploads_to = id.map(str::to_string);
        self.recipe_seen = Some(bytes);
        let (theirs, mut notes) = recipe.ops(self.prefab());
        if theirs == self.saved {
            return Ok((!notes.is_empty()).then_some(notes));
        }
        // What each side made of the edits both started from; one it took back is gone.
        let (kept, had) = (shared(&self.saved, &self.ops), shared(&self.saved, &theirs));
        let base = &self.saved[..kept.min(had)];
        let (new, mine) = (&theirs[had..], &self.ops[kept..]);
        for m in mine {
            let both = |t: &&Arc<Op>| m.target().is_some() && t.target() == m.target() && *t != m;
            if new.iter().any(|t| both(&t)) {
                notes.push(format!(
                    "{}: also changed by someone else; yours is kept",
                    m.label()
                ));
            }
        }
        // A toggle adds to lists that whole-list edits replace, so it goes after them.
        let mine_first =
            mine.iter().any(|o| replaces_lists(o)) && !new.iter().any(|o| replaces_lists(o));
        let parts = if mine_first { [mine, new] } else { [new, mine] };
        let ops: Vec<Arc<Op>> = [base, parts[0], parts[1]].concat();
        self.saved = theirs;
        notes.extend(self.replay(&ops));
        Ok(Some(notes))
    }

    /// Puts exactly these edits in force. Returns the ones that no longer fit, which are left
    /// out.
    fn replay(&mut self, ops: &[Arc<Op>]) -> Vec<String> {
        self.rewind_to(ops);
        let mut problems = Vec::new();
        let mut ids = Vec::new();
        for from in &ops[self.ops.len()..] {
            let mut op = Op::clone(from);
            renumber(&mut op, &ids);
            let asked = match &op {
                Op::AddComponent { id, .. } => *id,
                _ => None,
            };
            let label = op.label();
            if let Err(e) = self.apply(op) {
                problems.push(format!("{label}: {e}"));
                continue;
            }
            // The edit in force can say more than the file (an ID an older one lacks): that is
            // no unsaved change.
            let made = self.ops.last().expect("just applied").clone();
            if let Some(s) = self.saved.iter_mut().find(|s| Arc::ptr_eq(s, from)) {
                *s = made;
            }
            if let (Some(old), Some(Op::AddComponent { id: Some(new), .. })) =
                (asked, self.ops.last().map(Arc::as_ref))
                && old != *new
            {
                ids.push((old, *new));
            }
        }
        problems
    }

    /// Saves the edits, after picking up what others saved meanwhile. Returns the file and what
    /// is worth knowing about that merge.
    pub fn save_recipe(&mut self) -> Result<(PathBuf, Vec<String>), String> {
        let notes = self.sync_recipe()?.unwrap_or_default();
        let ops: Vec<&Op> = self.ops.iter().map(Arc::as_ref).collect();
        // Through text: `f32`s become the shortest decimals that read back the same.
        let ops = serde_json::to_string(&ops)
            .and_then(|t| serde_json::from_str::<Value>(&t))
            .map_err(|e| e.to_string())?;
        let mut recipe = self.seen()?;
        recipe.prefabs.insert(self.prefab().to_string(), ops);
        let path = self.recipe_path();
        self.recipe_seen = Some(recipe.write(&path)?);
        self.saved = self.ops.clone();
        Ok((path, notes))
    }

    /// The recipe file as last read.
    fn seen(&self) -> Result<Recipe, String> {
        let r = self.recipe_seen.as_deref().map(Recipe::parse);
        Ok(r.transpose()?.unwrap_or_default())
    }

    /// The avatar ID an upload updates: the one it was last uploaded to, or the prefab's own.
    pub fn blueprint(&self) -> Option<&str> {
        self.uploads_to.as_deref().or_else(|| {
            let c = self
                .components()
                .iter()
                .find(|c| c.kind == "PipelineManager")?;
            c.body
                .get("blueprintId")?
                .as_str()
                .filter(|id| id.starts_with("avtr_"))
        })
    }

    /// Whether [`Self::blueprint`] is from an upload here, and not what the package came with.
    pub fn uploaded_here(&self) -> bool {
        self.uploads_to.is_some()
    }

    /// Remembers the avatar ID uploads go to, in the recipe file at once (it exists on the
    /// account from then on). Unsaved edits stay unsaved.
    pub fn set_blueprint(&mut self, id: &str) -> Result<(), String> {
        let path = self.recipe_path();
        let now = read(&path)?;
        let current = now == self.recipe_seen;
        let mut recipe = match &now {
            Some(b) => Recipe::parse(b).map_err(|e| format!("{}: {e}", path.display()))?,
            None => Recipe::default(),
        };
        recipe
            .uploads
            .insert(self.prefab().to_string(), id.to_string().into());
        let bytes = recipe.write(&path)?;
        if current {
            self.recipe_seen = Some(bytes);
        }
        self.uploads_to = Some(id.to_string());
        Ok(())
    }
}
