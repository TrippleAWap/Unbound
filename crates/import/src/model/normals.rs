//! Normals and tangents for model meshes.

use super::Geometry;
use crate::math::{Vec3, add, cross, dot, normalize, scale, sub};

/// Which faces around a point share its normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Smoothing {
    /// Faces with a smoothing group in common.
    Groups,
    /// Faces at most this many degrees apart.
    Angle(f32),
}

/// How much each face counts toward a point's normal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weighting {
    Equal,
    /// Each corner's own edges, all counting the same: what older Unity versions do.
    Corner,
    Area,
    Angle,
    AreaAndAngle,
}

/// What each corner's face adds to the normal of its point.
struct Contributions {
    of_corner: Vec<Vec3>,
    face_of: Vec<u32>,
    face_normals: Vec<Vec3>,
}

fn contributions(g: &Geometry, positions: &[Vec3], weighting: Weighting) -> Contributions {
    let at = |c: usize| positions[g.corners[c].point as usize];
    let mut out = Contributions {
        of_corner: vec![[0.0; 3]; g.corners.len()],
        face_of: vec![0; g.corners.len()],
        face_normals: Vec::with_capacity(g.faces.len()),
    };
    for (i, f) in g.faces.iter().enumerate() {
        let corners = g.face_corners(f);
        let n = corners.len();
        let origin = at(corners.start);
        let mut area = [0.0; 3];
        for k in 1..n.saturating_sub(1) {
            let (a, b) = (at(corners.start + k), at(corners.start + k + 1));
            area = add(area, cross(sub(a, origin), sub(b, origin)));
        }
        let direction = normalize(area);
        out.face_normals.push(direction);
        for k in 0..n {
            let c = corners.start + k;
            let here = at(c);
            let to = sub(at(corners.start + (k + 1) % n), here);
            let from = sub(at(corners.start + (k + n - 1) % n), here);
            let angle = || dot(normalize(to), normalize(from)).clamp(-1.0, 1.0).acos();
            out.of_corner[c] = match weighting {
                Weighting::Equal => direction,
                Weighting::Area => area,
                Weighting::Angle => scale(direction, angle()),
                Weighting::AreaAndAngle => scale(area, angle()),
                Weighting::Corner => normalize(cross(to, from)),
            };
            out.face_of[c] = i as u32;
        }
    }
    out
}

/// A normal for every corner of `g`, with its points at `positions`.
pub fn compute(
    g: &Geometry,
    positions: &[Vec3],
    rule: Smoothing,
    weighting: Weighting,
) -> Vec<Vec3> {
    smooth(
        g,
        positions.len(),
        rule,
        &contributions(g, positions, weighting),
    )
}

fn smooth(g: &Geometry, points: usize, rule: Smoothing, from: &Contributions) -> Vec<Vec3> {
    let Contributions {
        of_corner,
        face_of,
        face_normals,
    } = from;
    // Corners of each point, as ranges of one list.
    let mut first = vec![0u32; points + 1];
    for c in &g.corners {
        first[c.point as usize + 1] += 1;
    }
    for i in 1..first.len() {
        first[i] += first[i - 1];
    }
    let mut next = first.clone();
    let mut around = vec![0u32; g.corners.len()];
    for (i, c) in g.corners.iter().enumerate() {
        let slot = &mut next[c.point as usize];
        around[*slot as usize] = i as u32;
        *slot += 1;
    }

    let smallest_cosine = match rule {
        Smoothing::Angle(a) => a.to_radians().cos() - 1e-5,
        Smoothing::Groups => 0.0,
    };
    let continues = |a: usize, b: usize| match rule {
        Smoothing::Groups => g.faces[a].smoothing & g.faces[b].smoothing != 0,
        Smoothing::Angle(_) => dot(face_normals[a], face_normals[b]) >= smallest_cosine,
    };
    let mut out = vec![[0.0; 3]; g.corners.len()];
    let mut surface: Vec<usize> = Vec::new();
    for p in 0..points {
        let corners = &around[first[p] as usize..first[p + 1] as usize];
        // The smooth surface each corner is part of: faces that continue over a shared edge.
        surface.clear();
        surface.extend(0..corners.len());
        for i in 1..corners.len() {
            let face = face_of[corners[i] as usize] as usize;
            let ends = edge_ends(g, face, corners[i]);
            for j in 0..i {
                let other = face_of[corners[j] as usize] as usize;
                let joined = surface[i] == surface[j];
                if joined || !continues(face, other) {
                    continue;
                }
                if edge_ends(g, other, corners[j])
                    .iter()
                    .any(|e| ends.contains(e))
                {
                    let (from, to) = (surface[i], surface[j]);
                    surface
                        .iter_mut()
                        .filter(|s| **s == from)
                        .for_each(|s| *s = to);
                }
            }
        }
        for (i, &c) in corners.iter().enumerate() {
            let same = corners
                .iter()
                .zip(&surface)
                .filter(|(_, s)| **s == surface[i]);
            let sum = same.fold([0.0; 3], |sum, (o, _)| add(sum, of_corner[*o as usize]));
            let n = normalize(sum);
            out[c as usize] = if n == [0.0; 3] {
                face_normals[face_of[c as usize] as usize]
            } else {
                n
            };
        }
    }
    out
}

/// The points at the far ends of the two edges that meet at a corner of a face.
fn edge_ends(g: &Geometry, face: usize, corner: u32) -> [u32; 2] {
    let f = &g.faces[face];
    let k = corner - f.first;
    [k + 1, k + f.count - 1].map(|k| g.corners[(f.first + k % f.count) as usize].point)
}

struct Surface<'a> {
    g: &'a Geometry,
    positions: &'a [Vec3],
    normals: &'a [Vec3],
    /// Triangles, and quads whole: MikkTSpace weighs a quad's corners by the quad.
    polygons: Vec<([u32; 4], usize)>,
    out: Vec<[f32; 4]>,
}

impl bevy_mikktspace::Geometry for Surface<'_> {
    fn num_faces(&self) -> usize {
        self.polygons.len()
    }
    fn num_vertices_of_face(&self, face: usize) -> usize {
        self.polygons[face].1
    }
    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        self.positions[self.g.corners[self.polygons[face].0[vert] as usize].point as usize]
    }
    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.normals[self.polygons[face].0[vert] as usize]
    }
    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        self.g.corners[self.polygons[face].0[vert] as usize].uvs[0]
    }
    fn set_tangent(
        &mut self,
        tangent: Option<bevy_mikktspace::TangentSpace>,
        face: usize,
        vert: usize,
    ) {
        if let Some(t) = tangent {
            self.out[self.polygons[face].0[vert] as usize] = t.tangent_encoded();
        }
    }
}

/// MikkTSpace tangents along the first UV set, per corner.
pub fn tangents(
    g: &Geometry,
    positions: &[Vec3],
    triangles: &[Vec<[u32; 3]>],
    normals: &[Vec3],
) -> Vec<[f32; 4]> {
    let quads = g.faces.iter().filter(|f| f.count == 4);
    let mut polygons: Vec<([u32; 4], usize)> = quads
        .map(|f| ([0, 1, 2, 3].map(|k| f.first + k), 4))
        .collect();
    let mut in_quad = vec![false; g.corners.len()];
    for (q, _) in &polygons {
        in_quad[q[0] as usize..=q[3] as usize].fill(true);
    }
    let others = triangles
        .iter()
        .flatten()
        .filter(|t| !in_quad[t[0] as usize]);
    polygons.extend(others.map(|t| ([t[0], t[1], t[2], 0], 3)));
    let mut s = Surface {
        g,
        positions,
        normals,
        polygons,
        out: vec![[1.0, 0.0, 0.0, 1.0]; g.corners.len()],
    };
    // It only fails on a mesh without triangles, which keeps the default.
    let _ = bevy_mikktspace::generate_tangents(&mut s);
    s.out
}
