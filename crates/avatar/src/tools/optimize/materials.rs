//! Follows references from asset to asset, such as to the materials that end up in an avatar's file.

use std::collections::HashSet;

use import::avatar::material_key;
use import::parallel;
use import::project::Project;

use super::super::clip_text;

/// How a material starts in a file, before its file ID.
const MATERIAL: &str = "--- !u!21 &";
const GUID: &str = "guid: ";
const GUID_LENGTH: usize = 32;

/// The keys of all materials that the asset `root` leads to, also of those that only animations
/// show or that belong to particles.
pub(crate) fn reachable_materials(project: &Project, root: &str) -> Vec<String> {
    in_reachable_files(project, &[root], &materials_in)
}

/// All that `find` finds in the YAML files that `roots` lead to, themselves included, given the
/// GUID and text of each.
pub(super) fn in_reachable_files<T: Send + Sync>(
    project: &Project,
    roots: &[&str],
    find: &(dyn Fn(&str, &str) -> Vec<T> + Sync),
) -> Vec<T> {
    let mut seen: HashSet<&str> = roots.iter().copied().collect();
    let mut files: Vec<&str> = seen.iter().copied().collect();
    let mut all = Vec::new();
    while !files.is_empty() {
        let read = parallel::map(&files, |guid| {
            let text = clip_text::of(project, guid).unwrap_or_default();
            (find(guid, text), guids_in(text))
        });
        files.clear();
        for (found, guids) in read {
            all.extend(found);
            let known = guids
                .into_iter()
                .filter(|g| project.assets.contains_key(*g));
            files.extend(known.filter(|g| seen.insert(g)));
        }
    }
    all
}

fn materials_in(guid: &str, text: &str) -> Vec<String> {
    let starts = text.match_indices(MATERIAL);
    let ids = starts.filter_map(|(at, start)| {
        let line = text[at + start.len()..].lines().next()?;
        line.split(' ').next()?.parse().ok()
    });
    ids.map(|id| material_key(guid, id)).collect()
}

fn guids_in(text: &str) -> HashSet<&str> {
    let starts = text.match_indices(GUID);
    starts
        .filter_map(|(at, start)| text.get(at + start.len()..at + start.len() + GUID_LENGTH))
        .collect()
}
