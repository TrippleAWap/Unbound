//! Scene hierarchy builder: GameObjects + Transforms + renderers, PPtrs resolved within the
//! bundle (spec §7 steps 4-7).

use std::collections::HashMap;

use crate::classes::{GameObject, PPtr, Transform};
use crate::error::Result;
use crate::loader::{LoadedBundle, ObjectRef};
use crate::serialized::class_id;

/// Renderer attached to a node.
#[derive(Debug, Clone, PartialEq)]
pub enum NodeRenderer {
    /// MeshFilter + MeshRenderer.
    Mesh {
        /// Renderer enabled flag.
        enabled: bool,
        /// Materials per submesh (`None` = missing/external, substitute a default).
        materials: Vec<Option<ObjectRef>>,
    },
    /// SkinnedMeshRenderer.
    Skinned {
        /// Renderer enabled flag.
        enabled: bool,
        /// Mesh.
        mesh: Option<ObjectRef>,
        /// Materials per submesh.
        materials: Vec<Option<ObjectRef>>,
        /// Bone node indices, parallel to the mesh bind poses.
        bones: Vec<Option<usize>>,
        /// Root bone node.
        root_bone: Option<usize>,
        /// Blend-shape weights (0..100).
        blend_shape_weights: Vec<f32>,
    },
}

/// One node of the hierarchy.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneNode {
    /// The GameObject, when it resolved.
    pub game_object: Option<ObjectRef>,
    /// The Transform.
    pub transform: ObjectRef,
    /// GameObject name.
    pub name: String,
    /// `m_IsActive`.
    pub active: bool,
    /// Layer.
    pub layer: u32,
    /// Local position (Unity space).
    pub local_position: [f32; 3],
    /// Local rotation `[x, y, z, w]`.
    pub local_rotation: [f32; 4],
    /// Local scale.
    pub local_scale: [f32; 3],
    /// Parent node.
    pub parent: Option<usize>,
    /// Child nodes, in `m_Children` order.
    pub children: Vec<usize>,
    /// Mesh from a MeshFilter.
    pub mesh: Option<ObjectRef>,
    /// Renderer.
    pub renderer: Option<NodeRenderer>,
    /// Stored in a scene bundle's shared-assets file ([`is_shared_assets_file`]): part of a
    /// prefab asset (terrain tree prototypes, objects scripts instantiate), not of the scene,
    /// so Unity neither draws it nor collides with it unless it is instantiated.
    pub asset: bool,
}

/// Whether a bundle file holds a scene's shared assets (`BuildPlayer-<scene>.sharedAssets`)
/// rather than the scene itself: GameObjects there are prefab assets.
pub fn is_shared_assets_file(name: &str) -> bool {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    name.to_ascii_lowercase().ends_with(".sharedassets")
}

/// The hierarchy of every Transform in a bundle.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    /// All nodes.
    pub nodes: Vec<SceneNode>,
    /// Nodes without a parent.
    pub roots: Vec<usize>,
    by_transform: HashMap<ObjectRef, usize>,
    by_game_object: HashMap<ObjectRef, usize>,
}

impl Scene {
    /// Builds the hierarchy. Objects that fail to decode are logged and skipped.
    pub fn build(bundle: &LoadedBundle) -> Result<Self> {
        let mut scene = Scene::default();
        let asset_files: Vec<bool> = bundle
            .files()
            .iter()
            .map(|f| is_shared_assets_file(&f.name))
            .collect();
        let mut transforms: Vec<(ObjectRef, Transform)> = Vec::new();
        for cid in [class_id::TRANSFORM, class_id::RECT_TRANSFORM] {
            for r in bundle.objects_of_class(cid) {
                match bundle.transform(r) {
                    Ok(t) => transforms.push((r, t)),
                    Err(e) => tracing::warn!(?r, error = %e, "skipping undecodable Transform"),
                }
            }
        }
        for (r, t) in &transforms {
            let go_ref = bundle.resolve(r.file, t.game_object);
            let go = go_ref.and_then(|g| match bundle.game_object(g) {
                Ok(go) => Some(go),
                Err(e) => {
                    tracing::warn!(?g, error = %e, "skipping undecodable GameObject");
                    None
                }
            });
            let idx = scene.nodes.len();
            scene.by_transform.insert(*r, idx);
            if let Some(g) = go_ref {
                scene.by_game_object.insert(g, idx);
            }
            scene.nodes.push(SceneNode {
                game_object: go_ref,
                transform: *r,
                name: go.as_ref().map(|g| g.name.clone()).unwrap_or_default(),
                active: go.as_ref().is_none_or(|g| g.is_active),
                layer: go.as_ref().map_or(0, |g| g.layer),
                local_position: t.local_position,
                local_rotation: t.local_rotation,
                local_scale: t.local_scale,
                parent: None,
                children: Vec::new(),
                mesh: None,
                renderer: None,
                asset: asset_files.get(r.file).copied().unwrap_or(false),
            });
        }

        // Parents from m_Father; children ordered by the parent's m_Children.
        for (i, (r, t)) in transforms.iter().enumerate() {
            scene.nodes[i].parent = bundle
                .resolve(r.file, t.father)
                .and_then(|f| scene.by_transform.get(&f).copied())
                .filter(|&p| p != i);
        }
        scene.break_cycles();
        // `listed[c]` marks nodes already placed in their parent's child list, which keeps this
        // linear in the node count (worlds can have 100k+ transforms).
        let mut listed = vec![false; scene.nodes.len()];
        for (i, (r, t)) in transforms.iter().enumerate() {
            let mut kids = Vec::new();
            for c in &t.children {
                let Some(c) = bundle
                    .resolve(r.file, *c)
                    .and_then(|c| scene.by_transform.get(&c).copied())
                else {
                    continue;
                };
                if scene.nodes[c].parent == Some(i) && !listed[c] {
                    listed[c] = true;
                    kids.push(c);
                }
            }
            scene.nodes[i].children = kids;
        }
        // Children whose father points at a node but are missing from its m_Children go last.
        for (j, done) in listed.iter_mut().enumerate() {
            if *done {
                continue;
            }
            if let Some(p) = scene.nodes[j].parent {
                *done = true;
                scene.nodes[p].children.push(j);
            }
        }
        scene.roots = (0..scene.nodes.len())
            .filter(|&i| scene.nodes[i].parent.is_none())
            .collect();

        // Components.
        for i in 0..scene.nodes.len() {
            let Some(g) = scene.nodes[i].game_object else {
                continue;
            };
            let Ok(go) = bundle.game_object(g) else {
                continue;
            };
            scene.attach_components(bundle, i, g.file, &go);
        }
        Ok(scene)
    }

    fn break_cycles(&mut self) {
        let n = self.nodes.len();
        for start in 0..n {
            let mut cur = self.nodes[start].parent;
            let mut steps = 0;
            while let Some(p) = cur {
                steps += 1;
                if p == start || steps > n {
                    tracing::warn!(node = start, "transform parent cycle; detaching");
                    self.nodes[start].parent = None;
                    break;
                }
                cur = self.nodes[p].parent;
            }
        }
    }

    fn attach_components(&mut self, bundle: &LoadedBundle, i: usize, file: usize, go: &GameObject) {
        for c in &go.components {
            let Some(cr) = bundle.resolve(file, *c) else {
                continue;
            };
            match bundle.class_id(cr) {
                Some(class_id::MESH_FILTER) => match bundle.mesh_filter(cr) {
                    Ok(mf) => self.nodes[i].mesh = bundle.resolve(cr.file, mf.mesh),
                    Err(e) => tracing::warn!(?cr, error = %e, "bad MeshFilter"),
                },
                Some(class_id::MESH_RENDERER) => match bundle.mesh_renderer(cr) {
                    Ok(mr) => {
                        self.nodes[i].renderer = Some(NodeRenderer::Mesh {
                            enabled: mr.base.enabled,
                            materials: mr
                                .base
                                .materials
                                .iter()
                                .map(|p| bundle.resolve(cr.file, *p))
                                .collect(),
                        })
                    }
                    Err(e) => tracing::warn!(?cr, error = %e, "bad MeshRenderer"),
                },
                Some(class_id::SKINNED_MESH_RENDERER) => match bundle.skinned_mesh_renderer(cr) {
                    Ok(s) => {
                        let node_of = |p: PPtr| {
                            bundle
                                .resolve(cr.file, p)
                                .and_then(|t| self.by_transform.get(&t).copied())
                        };
                        let bones = s.bones.iter().map(|b| node_of(*b)).collect();
                        let root_bone = s.root_bone.and_then(node_of);
                        self.nodes[i].renderer = Some(NodeRenderer::Skinned {
                            enabled: s.base.enabled,
                            mesh: bundle.resolve(cr.file, s.mesh),
                            materials: s
                                .base
                                .materials
                                .iter()
                                .map(|p| bundle.resolve(cr.file, *p))
                                .collect(),
                            bones,
                            root_bone,
                            blend_shape_weights: s.blend_shape_weights,
                        });
                    }
                    Err(e) => tracing::warn!(?cr, error = %e, "bad SkinnedMeshRenderer"),
                },
                _ => {}
            }
        }
    }

    /// Node for a Transform reference.
    pub fn node_for_transform(&self, r: ObjectRef) -> Option<usize> {
        self.by_transform.get(&r).copied()
    }

    /// Node for a GameObject reference (e.g. the manifest's main asset).
    pub fn node_for_game_object(&self, r: ObjectRef) -> Option<usize> {
        self.by_game_object.get(&r).copied()
    }

    /// `root` and all its descendants in depth-first pre-order.
    pub fn descendants(&self, root: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut seen = vec![false; self.nodes.len()];
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            if i >= self.nodes.len() || seen[i] {
                continue;
            }
            seen[i] = true;
            out.push(i);
            stack.extend(self.nodes[i].children.iter().rev());
        }
        out
    }

    /// Local TRS matrix of a node, column-major, Unity space.
    pub fn local_matrix(&self, i: usize) -> [f32; 16] {
        let n = &self.nodes[i];
        trs(n.local_position, n.local_rotation, n.local_scale)
    }

    /// World matrices for all nodes, column-major (parent * local).
    pub fn world_matrices(&self) -> Vec<[f32; 16]> {
        let mut out = vec![IDENTITY; self.nodes.len()];
        for &r in &self.roots {
            for i in self.descendants(r) {
                let local = self.local_matrix(i);
                out[i] = match self.nodes[i].parent {
                    Some(p) => mul(&out[p], &local),
                    None => local,
                };
            }
        }
        out
    }
}

const IDENTITY: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// Column-major TRS composition.
pub fn trs(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> [f32; 16] {
    let [x, y, z, w] = q;
    let (xx, yy, zz) = (x * x, y * y, z * z);
    let (xy, xz, yz, wx, wy, wz) = (x * y, x * z, y * z, w * x, w * y, w * z);
    [
        (1.0 - 2.0 * (yy + zz)) * s[0],
        (2.0 * (xy + wz)) * s[0],
        (2.0 * (xz - wy)) * s[0],
        0.0,
        (2.0 * (xy - wz)) * s[1],
        (1.0 - 2.0 * (xx + zz)) * s[1],
        (2.0 * (yz + wx)) * s[1],
        0.0,
        (2.0 * (xz + wy)) * s[2],
        (2.0 * (yz - wx)) * s[2],
        (1.0 - 2.0 * (xx + yy)) * s[2],
        0.0,
        t[0],
        t[1],
        t[2],
        1.0,
    ]
}

fn mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut o = [0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    o
}

#[cfg(test)]
mod asset_tests {
    use super::*;

    #[test]
    fn shared_assets_files_hold_prefab_assets() {
        assert!(is_shared_assets_file("BuildPlayer-Main.sharedAssets"));
        assert!(is_shared_assets_file(
            "archive:/CAB-0123/BuildPlayer-Main.sharedassets"
        ));
        assert!(!is_shared_assets_file("BuildPlayer-Main"));
        assert!(!is_shared_assets_file("CAB-0123abcd"));
        assert!(!is_shared_assets_file("BuildPlayer-Main.resS"));
    }

    #[test]
    fn synthetic_world_nodes_belong_to_the_scene() {
        let b = LoadedBundle::from_bytes(
            crate::synthetic::world_bundle(),
            &crate::LoadOptions::default(),
        )
        .unwrap();
        let s = Scene::build(&b).unwrap();
        assert!(!s.nodes.is_empty() && s.nodes.iter().all(|n| !n.asset));
    }
}
