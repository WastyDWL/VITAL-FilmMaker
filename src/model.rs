//! RF2 local meshes and original SID/SKN material substitutions. All files remain in the installed game.
use crate::{
    asset::{safe_relative, Asset, ClipInfo, GameRoot, Kind, ModelParts},
    rf2::PoseTape,
    world::{self, Batch, MeshScene, Vertex},
};
use encoding_rs::WINDOWS_1251;
use std::{
    borrow::Cow,
    collections::HashMap,
    fs, io,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};
fn bad(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn u16(b: &[u8], p: usize) -> io::Result<u16> {
    b.get(p..p + 2)
        .map(|s| u16::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| bad("RF2 mesh u16"))
}
fn u32(b: &[u8], p: usize) -> io::Result<u32> {
    b.get(p..p + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| bad("RF2 mesh u32"))
}
fn f32(b: &[u8], p: usize) -> io::Result<f32> {
    Ok(f32::from_bits(u32(b, p)?))
}
fn chunk(b: &[u8], p: usize, n: usize) -> io::Result<&[u8]> {
    b.get(p..p.checked_add(n).ok_or_else(|| bad("RF2 mesh overflow"))?)
        .ok_or_else(|| bad("RF2 mesh truncated"))
}
#[derive(Clone, Debug)]
pub struct ModelRef {
    pub rf2: String,
    pub skin: Option<String>,
    pub model_id: Option<u32>,
}
pub fn model_string(s: &str) -> Option<ModelRef> {
    let mut files = s.split(':').next()?.split(';');
    let model = files.next()?.trim().replace('\\', "/");
    if model.is_empty() {
        return None;
    }
    let rf2 = format!("rf2/{model}");
    let skin = files
        .next()
        .map(|s| format!("Skin/{}", s.trim().replace('\\', "/")))
        .map(|s| s.split('(').next().unwrap_or(&s).to_string());
    if !safe_relative(&rf2) || skin.as_ref().is_some_and(|s| !safe_relative(s)) {
        return None;
    }
    Some(ModelRef {
        rf2,
        skin,
        model_id: None,
    })
}
pub fn source(a: &Asset) -> Option<ModelRef> {
    match a.kind {
        Kind::Model => a.relative.as_ref().map(|p| ModelRef {
            rf2: p.clone(),
            skin: None,
            model_id: None,
        }),
        Kind::Sid => {
            let mut source = model_string(
                a.details
                    .iter()
                    .find_map(|s| s.strip_prefix("RF2 / SKN: "))?,
            )?;
            source.model_id = a
                .details
                .iter()
                .find_map(|s| {
                    s.strip_prefix("Model ID: ")
                        .and_then(|v| v.split_whitespace().next())
                        .and_then(|v| v.parse::<u32>().ok())
                })
                .filter(|id| *id != 0);
            Some(source)
        }
        _ => None,
    }
}
/// Native pwGetDrawModel: Scenary ID takes precedence over stale editor Model File.
/// Filmmaker's automatic scene contains only set dressing; manually added SID/RF2 are unchanged.
#[derive(Debug)]
pub enum PlacedResolution {
    Hidden,
    Missing,
    Visible(ModelRef),
}
pub fn placed_source(e: &world::PlacedEntity, sid: Option<&Asset>) -> PlacedResolution {
    if e.layer != 0 || !e.condition.is_empty() {
        return PlacedResolution::Hidden;
    }
    let static_class = matches!(
        e.class.as_str(),
        "elod" | "andr" | "abtn" | "ebrk" | "ebar" | "body"
    );
    if !static_class {
        return PlacedResolution::Hidden;
    }
    if e.sid == 0 && e.model.is_empty() {
        return PlacedResolution::Hidden;
    }
    let kind = sid.and_then(|a| {
        a.details.iter().find_map(|s| {
            s.split_once("тип: ")
                .and_then(|(_, s)| s.split_whitespace().next())
                .and_then(|s| s.parse::<u8>().ok())
        })
    });
    if e.class == "body" && kind.is_some_and(|k| k != 0 && !(k == 3 && e.sid == 2612)) {
        return PlacedResolution::Hidden;
    }
    let src = if e.sid != 0 {
        sid.and_then(source)
    } else {
        model_string(&e.model)
    };
    let Some(src) = src else {
        return PlacedResolution::Missing;
    };
    let path = src.rf2.to_ascii_lowercase();
    let first = path
        .strip_prefix("rf2/")
        .unwrap_or(&path)
        .split('/')
        .next()
        .unwrap_or("");
    if [
        "actors",
        "characters",
        "inventory",
        "vehicles",
        "vehicle",
        "transport",
        "cars",
        "boats",
        "aircraft",
        "animals",
        "animal",
        "specifik",
        "weapons",
        "weapon",
        "quest",
        "missions",
        "mission",
        "items",
    ]
    .contains(&first)
        || path.contains("/vehicles/")
        || path.contains("/quest/")
    {
        return PlacedResolution::Hidden;
    }
    PlacedResolution::Visible(src)
}
fn skin(g: &GameRoot, p: Option<&str>) -> HashMap<String, String> {
    let Some(p) = p.filter(|p| safe_relative(p)) else {
        return HashMap::new();
    };
    let Ok(b) = fs::read(g.0.join(p)) else {
        return HashMap::new();
    };
    let s = WINDOWS_1251.decode(&b).0;
    let mut out = HashMap::new();
    let mut active = true;
    for line in s.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            active = l.eq_ignore_ascii_case("[variant1]");
            continue;
        }
        if active {
            let mut w = l.split_whitespace();
            if let (Some(a), Some(b)) = (w.next(), w.next()) {
                out.insert(a.to_ascii_uppercase(), b.to_owned());
            }
        }
    }
    out
}
#[derive(Clone)]
struct SkinVertex {
    raw: [f32; 3],
    normal: [f32; 3],
    weights: [(usize, f32); 3],
}
/// A named group is an original render-part bit. Descendant bones inherit their parent's
/// group(s), as in the original RF2 hierarchy; never use the material/mesh ordinal.
fn bone_visibility_groups(bones: &[(String, Option<usize>)]) -> Vec<u32> {
    let own: Vec<u32> = bones
        .iter()
        .map(|(name, _)| {
            let n = name.to_ascii_uppercase();
            let Some(n) = n.strip_prefix("GRH_").or_else(|| n.strip_prefix("GR_")) else {
                return 0;
            };
            let digits: String = n.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits
                .parse::<u32>()
                .ok()
                .filter(|v| *v < 32)
                .map_or(0, |v| 1u32 << v)
        })
        .collect();
    (0..bones.len())
        .map(|i| {
            let mut cur = Some(i);
            let mut mask = 0;
            for _ in 0..bones.len() {
                let Some(b) = cur.filter(|b| *b < bones.len()) else {
                    break;
                };
                mask |= own[b];
                cur = bones[b].1;
            }
            mask
        })
        .collect()
}
/// Tiny game-header cache. Never retain the full QRC; invalidate on file metadata change.
fn model_part_headers(g: &GameRoot, path: &str, model_id: Option<u32>) -> Vec<ModelParts> {
    type Key = (PathBuf, u64, Option<std::time::SystemTime>);
    static CACHE: OnceLock<Mutex<Option<(Key, Vec<ModelParts>)>>> = OnceLock::new();
    let file = g.0.join("resource.qrc");
    let Ok(meta) = fs::metadata(&file) else {
        return vec![];
    };
    let key = (file.clone(), meta.len(), meta.modified().ok());
    let Ok(mut cache) = CACHE.get_or_init(|| Mutex::new(None)).lock() else {
        return vec![];
    };
    if cache.as_ref().is_none_or(|(k, _)| *k != key) {
        let Ok(headers) = fs::read(file).and_then(|d| crate::asset::parse_model_parts(&d)) else {
            return vec![];
        };
        *cache = Some((key, headers));
    }
    cache
        .as_ref()
        .map(|(_, headers)| {
            headers
                .iter()
                .filter(|h| h.rf2.eq_ignore_ascii_case(path) || model_id == Some(h.id))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}
type FaceMat = [[f64; 4]; 4];
fn face_matrix(m: [[f32; 4]; 4]) -> FaceMat {
    m.map(|r| r.map(|v| v as f64))
}
fn face_mul(a: FaceMat, b: FaceMat) -> FaceMat {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}
fn face_inverse(m: FaceMat) -> Option<FaceMat> {
    let a = m[0][0];
    let b = m[0][1];
    let c = m[0][2];
    let d = m[1][0];
    let e = m[1][1];
    let f = m[1][2];
    let g = m[2][0];
    let h = m[2][1];
    let i = m[2][2];
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if !det.is_finite() || det.abs() < 1e-9 {
        return None;
    }
    let mut inv = [
        [
            (e * i - f * h) / det,
            (c * h - b * i) / det,
            (b * f - c * e) / det,
            0.,
        ],
        [
            (f * g - d * i) / det,
            (a * i - c * g) / det,
            (c * d - a * f) / det,
            0.,
        ],
        [
            (d * h - e * g) / det,
            (b * g - a * h) / det,
            (a * e - b * d) / det,
            0.,
        ],
        [0., 0., 0., 1.],
    ];
    for j in 0..3 {
        inv[3][j] = -(0..3).map(|k| m[3][k] * inv[k][j]).sum::<f64>();
    }
    inv.iter().flatten().all(|v| v.is_finite()).then_some(inv)
}
fn face_local(
    world: &[[[f32; 4]; 4]],
    info: &[(String, Option<usize>)],
    bone: usize,
) -> Option<FaceMat> {
    let w = face_matrix(*world.get(bone)?);
    let Some(parent) = info.get(bone)?.1 else {
        return Some(w);
    };
    Some(face_mul(w, face_inverse(face_matrix(*world.get(parent)?))?))
}
fn face_rotation_xyz(e: [f32; 3]) -> FaceMat {
    let (a, b) = (e[0] as f64).to_radians().sin_cos();
    let (c, d) = (e[1] as f64).to_radians().sin_cos();
    let (f, g) = (e[2] as f64).to_radians().sin_cos();
    let rx = [
        [1., 0., 0., 0.],
        [0., b, a, 0.],
        [0., -a, b, 0.],
        [0., 0., 0., 1.],
    ];
    let ry = [
        [d, 0., -c, 0.],
        [0., 1., 0., 0.],
        [c, 0., d, 0.],
        [0., 0., 0., 1.],
    ];
    let rz = [
        [g, f, 0., 0.],
        [-f, g, 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ];
    face_mul(face_mul(rx, ry), rz)
}
fn native_face_delta(neutral: FaceMat, opened: FaceMat) -> Option<crate::rig::BoneEdit> {
    // RF2 applies the artist Euler rotation as R * local, so the exact
    // relative matrix is opened * inverse(neutral), not the reverse.
    let d = face_mul(opened, face_inverse(neutral)?);
    let y = (-d[0][2]).clamp(-1., 1.).asin();
    let (x, z) = if y.cos().abs() > 1e-6 {
        (d[1][2].atan2(d[2][2]), d[0][1].atan2(d[0][0]))
    } else {
        ((-d[2][1]).atan2(d[1][1]), 0.)
    };
    let rotation = [
        x.to_degrees() as f32,
        y.to_degrees() as f32,
        z.to_degrees() as f32,
    ];
    let translation = std::array::from_fn(|k| (opened[3][k] - neutral[3][k]) as f32);
    let edit = crate::rig::BoneEdit {
        rotation,
        translation,
    };
    if !edit.valid() {
        return None;
    }
    // Refuse to invent an Euler representation for a malformed/scaled delta.
    let actual = face_mul(face_rotation_xyz(rotation), neutral);
    if (0..3).any(|j| (0..3).any(|k| (actual[j][k] - opened[j][k]).abs() > 0.005)) {
        return None;
    }
    Some(edit)
}

/// Measured displacement in the decoded native frame-zero pose when testing a mouth-bone axis.
/// This is a geometric calibration aid, not inferred phonetic animation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouthAxisPreview {
    pub axis: u8,
    pub degrees: f32,
    pub moved_vertices: usize,
    pub centroid_delta: [f32; 3],
    pub max_displacement: f32,
}
pub struct ActorModel {
    pub source: ModelRef,
    pub mesh: MeshScene,
    skin: Vec<Vec<SkinVertex>>,
    model_parts: Vec<ModelParts>,
    triangle_groups: Vec<Vec<u32>>,
    pub tape: Option<PoseTape>,
}
impl ActorModel {
    /// Stock and exported native cutscene RF2 have an authored local origin.
    /// Their PORT_ZERO compensation is already encoded by the scene transform.
    /// Ground-normalizing the bind mesh here would add a second, incorrect
    /// displacement (often the entire height of a character).
    pub fn ground_offset(&self) -> f32 {
        if self
            .source
            .rf2
            .replace('\\', "/")
            .to_ascii_lowercase()
            .starts_with("rf2/cutscenes/")
        {
            0.
        } else {
            -self.mesh.min[1]
        }
    }
    pub fn material_index(g: &GameRoot) -> HashMap<String, PathBuf> {
        let mut ix = HashMap::new();
        world::index_materials(&g.0, &g.0.join("materials"), &mut ix);
        ix
    }
    pub fn load(g: &GameRoot, source: ModelRef) -> io::Result<Self> {
        Self::load_indexed(g, source, &Self::material_index(g))
    }
    pub fn load_indexed(
        g: &GameRoot,
        source: ModelRef,
        ix: &HashMap<String, PathBuf>,
    ) -> io::Result<Self> {
        if !safe_relative(&source.rf2) || !source.rf2.to_ascii_lowercase().starts_with("rf2/") {
            return Err(bad("RF2 source path"));
        }
        let b = fs::read(g.0.join(&source.rf2))?;
        if b.len() < 0x5a || !matches!(u16(&b, 0)?, 0x4568 | 0x4569) {
            return Err(bad("RF2 header"));
        }
        let mo = u32(&b, 6)? as usize;
        let n = u16(&b, mo)? as usize;
        let mut p = mo + 2;
        let mut mats = vec![];
        for _ in 0..n {
            let len = *b.get(p).ok_or_else(|| bad("RF2 material name"))? as usize;
            let raw = chunk(&b, p + 1, len)?;
            let name = WINDOWS_1251
                .decode(raw)
                .0
                .trim_end_matches('\0')
                .to_string();
            mats.push(name);
            p += 1 + len;
        }
        let overrides = skin(g, source.skin.as_deref());

        let o = u32(&b, 14)? as usize;
        let size = u32(&b, o)? as usize;
        if size < 22 {
            return Err(bad("RF2 has no render mesh"));
        }
        let s = chunk(&b, o + 4, size)?;
        let counts = (0..6)
            .map(|i| u16(s, 6 + i * 2))
            .collect::<io::Result<Vec<_>>>()?;
        let nlod = u16(s, 20)? as usize;
        if nlod > 64 {
            return Err(bad("RF2 LOD count"));
        }
        let mut q = 22;
        let mut batches = vec![];
        let mut skin_parts = vec![];
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let (mut total_v, mut total_t, mut missing) = (0, 0, 0);
        let kinds = [(36, 1), (44, 1), (40, 2), (48, 2), (44, 3), (52, 3)];
        for (kind, &count) in counts.iter().enumerate() {
            let (stride, nw) = kinds[kind];
            for _ in 0..count {
                let h = chunk(s, q, 42)?;
                q += 42;
                let mat = u16(h, 0)? as usize;
                let nv = u16(h, 8)? as usize;
                let nt = u16(h, 10)? as usize;
                let pal = &h[13..13 + (h[12] as usize).min(29)];
                let faces = chunk(s, q, nt * 6)?;
                q += nt * 6;
                let data = chunk(s, q, nv * stride)?;
                q += nv * stride;
                let mut v = vec![];
                let mut sv = vec![];
                let mut indices = vec![];
                for i in 0..nt * 3 {
                    let f = u16(faces, i * 2)? as u32;
                    if f >= nv as u32 {
                        return Err(bad("RF2 invalid triangle index"));
                    }
                    indices.push(f)
                }
                for i in 0..nv {
                    let d = chunk(data, i * stride, stride)?;
                    let pos = [f32(d, 0)?, f32(d, 4)?, f32(d, 8)?];
                    if !pos.iter().all(|v| v.is_finite()) {
                        return Err(bad("RF2 nonfinite vertex"));
                    }
                    let index = |i: usize| pal.get(i).copied().map(|v| v as usize).unwrap_or(i);
                    let (weights, normal_at) = match nw {
                        1 => ([(index(u32(d, 12)? as usize), 1.), (0, 0.), (0, 0.)], 16),
                        2 => {
                            let a = f32(d, 12)?;
                            (
                                [
                                    (index(d[16] as usize), a),
                                    (index(d[17] as usize), 1. - a),
                                    (0, 0.),
                                ],
                                20,
                            )
                        }
                        _ => {
                            let a = f32(d, 12)?;
                            let b = f32(d, 16)?;
                            (
                                [
                                    (index(d[20] as usize), a),
                                    (index(d[21] as usize), b),
                                    (index(d[22] as usize), 1. - a - b),
                                ],
                                24,
                            )
                        }
                    };
                    let pos_m = pos.map(|x| x / 100.);
                    for k in 0..3 {
                        min[k] = min[k].min(pos_m[k]);
                        max[k] = max[k].max(pos_m[k]);
                    }
                    let normal = [
                        f32(d, normal_at)?,
                        f32(d, normal_at + 4)?,
                        f32(d, normal_at + 8)?,
                    ];
                    v.push(Vertex {
                        position: pos_m,
                        normal,
                        color: 0xff000000,
                        uv: [f32(d, normal_at + 12)?, f32(d, normal_at + 16)?],
                        light_uv: [0.5, 0.5],
                        mask_uv: [0.5, 0.5],
                    });
                    sv.push(SkinVertex {
                        raw: pos,
                        normal,
                        weights,
                    });
                }
                let name = mats.get(mat).map(|s| s.as_str()).unwrap_or("UNKNOWN");
                let name = overrides
                    .get(&name.to_ascii_uppercase())
                    .map(|s| s.as_str())
                    .unwrap_or(name);
                let material = world::material(g, ix, name, 0, 0);
                if material.texture.is_none() {
                    missing += 1;
                }
                total_v += nv;
                total_t += nt;
                batches.push(Batch {
                    material,
                    lightmap: None,
                    vertices: v,
                    indices,
                    time_colors: vec![],
                });
                skin_parts.push(sv);
            }
        }
        for _ in 0..nlod {
            for _ in 0..batches.len() {
                let h = chunk(s, q, 42)?;
                q += 42;
                let nt = u16(h, 10)? as usize;
                chunk(s, q, nt * 6)?;
                q += nt * 6;
            }
        }
        if q != s.len() {
            return Err(bad("RF2 render mesh size mismatch"));
        }
        if total_v == 0 {
            return Err(bad("RF2 has no visible mesh"));
        }
        let tape = PoseTape::read(&b).ok();
        let groups = tape
            .as_ref()
            .map(|t| bone_visibility_groups(&t.bone_info()))
            .unwrap_or_default();
        let model_parts = if groups.iter().any(|g| *g != 0) {
            model_part_headers(g, &source.rf2, source.model_id)
        } else {
            vec![]
        };
        // For each triangle record the relevant original groups. Mixed boundary triangles
        // are culled rather than stretching one or two hidden vertices to the origin.
        let possible_hidden = model_parts.iter().fold(0u32, |m, h| m | h.required);
        let triangle_groups = if possible_hidden != 0 {
            batches
                .iter()
                .zip(&skin_parts)
                .map(|(b, skin)| {
                    let v: Vec<_> = skin
                        .iter()
                        .map(|s| {
                            s.weights
                                .iter()
                                .filter(|(_, w)| *w > 1e-6)
                                .fold(0u32, |m, (i, _)| m | groups.get(*i).copied().unwrap_or(0))
                                & possible_hidden
                        })
                        .collect();
                    b.indices
                        .chunks_exact(3)
                        .map(|tri| tri.iter().fold(0u32, |m, i| m | v[*i as usize]))
                        .collect()
                })
                .collect()
        } else {
            vec![]
        };
        let mesh = MeshScene {
            name: source.rf2.clone(),
            batches,
            lightmaps: vec![],
            masks: vec![],
            min,
            max,
            vertices: total_v,
            triangles: total_t,
            missing_mat: missing,
            cells: 0,
            entities: vec![],
            grids: vec![],
            detail_grids: vec![],
        };
        Ok(Self {
            source,
            mesh,
            skin: skin_parts,
            model_parts,
            triangle_groups,
            tape,
        })
    }
    /// Native formula: ~ReqParts | (rand & ~RndParts) | clip.parts.
    /// Use the deterministic legal random value zero in the editor: no random accessory
    /// flicker between previews, renders, or reopening the same project.
    pub fn visible_parts(&self, clip: Option<&ClipInfo>) -> u32 {
        let id = self.source.model_id.or_else(|| clip.map(|c| c.model_id));
        let header = id
            .and_then(|id| self.model_parts.iter().find(|h| h.id == id))
            .or_else(|| {
                if id.is_none() {
                    self.model_parts.first()
                } else {
                    None
                }
            });
        let base = header.map_or(u32::MAX, |h| !h.required);
        base | clip
            .filter(|c| header.is_some_and(|h| h.id == c.model_id))
            .map_or(0, |c| c.parts)
    }
    /// Return the original index order excluding triangles that use a hidden RF2 group.
    /// No vertex/material slots are renumbered, so persisted material overrides still work.
    pub fn visible_indices(&self, batch: usize, visible: u32) -> Cow<'_, [u32]> {
        let Some(b) = self.mesh.batches.get(batch) else {
            return Cow::Borrowed(&[]);
        };
        let Some(groups) = self.triangle_groups.get(batch) else {
            return Cow::Borrowed(&b.indices);
        };
        let hidden = !visible;
        if hidden == 0 || !groups.iter().any(|g| g & hidden != 0) {
            return Cow::Borrowed(&b.indices);
        }
        Cow::Owned(
            b.indices
                .chunks_exact(3)
                .zip(groups)
                .filter(|(_, g)| **g & hidden == 0)
                .flat_map(|(tri, _)| tri.iter().copied())
                .collect(),
        )
    }
    pub fn visible_triangles(&self, clip: Option<&ClipInfo>) -> usize {
        let mask = self.visible_parts(clip);
        (0..self.mesh.batches.len())
            .map(|i| self.visible_indices(i, mask).len() / 3)
            .sum()
    }
    pub fn apply_rig_materials(&mut self, g: &GameRoot, rig: &crate::rig::Rig) -> io::Result<()> {
        let mut ix = Self::material_index(g);
        for over in &rig.materials {
            if !safe_relative(&over.relative) {
                return Err(bad("Material path"));
            }
            let rel = over.relative.replace('\\', "/");
            let low = rel.to_lowercase();
            let batch = self
                .mesh
                .batches
                .get_mut(over.batch)
                .ok_or_else(|| bad("Material batch"))?;
            if over.texture_only {
                if !low.starts_with("textures/") || !g.0.join(&rel).is_file() {
                    return Err(bad("Texture resource"));
                }
                batch.material.texture = Some(g.0.join(&rel));
            } else {
                if !low.starts_with("materials/") || !g.0.join(&rel).is_file() {
                    return Err(bad("MAT resource"));
                }
                let name = std::path::Path::new(&rel)
                    .file_stem()
                    .and_then(|v| v.to_str())
                    .ok_or_else(|| bad("MAT file"))?;
                ix.insert(name.to_ascii_uppercase(), g.0.join(&rel));
                batch.material = world::material(g, &ix, name, 0, 0);
            }
        }
        Ok(())
    }
    pub fn check_skin(g: &GameRoot, source: &ModelRef, relative: &str) -> io::Result<bool> {
        if !safe_relative(relative) || !relative.to_lowercase().starts_with("skin/") {
            return Ok(false);
        }
        let original = Self::load(
            g,
            ModelRef {
                rf2: source.rf2.clone(),
                skin: None,
                model_id: source.model_id,
            },
        )?;
        let mapping = skin(g, Some(relative));
        Ok(original
            .mesh
            .batches
            .iter()
            .any(|b| mapping.contains_key(&b.material.name.to_ascii_uppercase())))
    }
    /// Counts actual skinned vertices with positive native RF2 influence on each
    /// bone or its descendants. A vertex counts once per bone even when several
    /// of its original blend weights reference descendants in the same subtree.
    /// This disambiguates the duplicated GR_08_MOUTH names in the SDK actors.
    pub fn bone_subtree_influence_counts(&self) -> Vec<usize> {
        let Some(tape) = &self.tape else {
            return Vec::new();
        };
        let info = tape.bone_info();
        let mut counts = vec![0usize; info.len()];
        let mut stamp = vec![0usize; info.len()];
        let mut epoch = 0usize;
        for v in self.skin.iter().flatten() {
            epoch += 1;
            for &(idx, w) in &v.weights {
                if !w.is_finite() || w <= 0.0001 {
                    continue;
                }
                let mut next = Some(idx);
                while let Some(i) = next.filter(|i| *i < info.len()) {
                    if stamp[i] == epoch {
                        break;
                    }
                    stamp[i] = epoch;
                    counts[i] += 1;
                    next = info[i].1.filter(|parent| *parent < i);
                }
            }
        }
        counts
    }

    /// Probe signed local rotations against actual native skinning. The displacement
    /// is measured in model metres in decoded frame zero (not raw bind axes). A negative centroid Y
    /// may be a useful opening candidate but does not prove a good mouth shape.
    /// The caller can display and confirm the six alternatives before baking.
    pub fn mouth_axis_calibration(
        &self,
        bone: usize,
        angle: f32,
    ) -> io::Result<Vec<MouthAxisPreview>> {
        let Some(tape) = &self.tape else {
            return Err(bad("RF2 animation tape absent"));
        };
        let info = tape.bone_info();
        let candidates =
            crate::dialogue::mouth_candidates(&info, &self.bone_subtree_influence_counts());
        if !candidates.iter().any(|c| c.bone == bone)
            || !angle.is_finite()
            || angle.abs() < 0.1
            || angle.abs() > 45.0
        {
            return Err(bad("Unsupported mouth bone or calibration angle"));
        }
        let mut subtree = vec![false; info.len()];
        subtree[bone] = true;
        for i in bone + 1..info.len() {
            subtree[i] = info[i]
                .1
                .is_some_and(|parent| parent < i && subtree[parent]);
        }
        let base_m = tape.evaluate(0, tape.frames() == 0, &[])?.0;
        let base = self.skin_with_matrices(&base_m)?;
        let mut result = Vec::with_capacity(6);
        for axis in 0..3 {
            for sign in [1.0, -1.0] {
                let degrees = angle.abs() * sign;
                let mut edits = vec![crate::rig::BoneEdit::default(); info.len()];
                edits[bone].rotation[axis] = degrees;
                let m = tape.evaluate(0, tape.frames() == 0, &edits)?.0;
                let moved = self.skin_with_matrices(&m)?;
                let mut count = 0usize;
                let mut sum = [0.0f64; 3];
                let mut weights = 0.0f64;
                let mut max = 0.0f32;
                for ((before, after), skin) in base.iter().zip(&moved).zip(&self.skin) {
                    for ((a, b), sv) in before.iter().zip(after).zip(skin) {
                        let amount = sv
                            .weights
                            .iter()
                            .filter(|(i, w)| {
                                w.is_finite()
                                    && *w > 0.0001
                                    && subtree.get(*i).copied().unwrap_or(false)
                            })
                            .map(|(_, w)| *w as f64)
                            .sum::<f64>();
                        if amount <= 0.0 {
                            continue;
                        }
                        let delta =
                            std::array::from_fn::<_, 3, _>(|k| b.position[k] - a.position[k]);
                        let length = delta.iter().map(|d| d * d).sum::<f32>().sqrt();
                        if !length.is_finite() {
                            return Err(bad("Invalid calibrated vertex"));
                        }
                        if length > 0.00001 {
                            count += 1;
                        }
                        max = max.max(length);
                        for k in 0..3 {
                            sum[k] += delta[k] as f64 * amount;
                        }
                        weights += amount;
                    }
                }
                if weights > 0.0 {
                    result.push(MouthAxisPreview {
                        axis: axis as u8,
                        degrees,
                        moved_vertices: count,
                        centroid_delta: sum.map(|v| (v / weights) as f32),
                        max_displacement: max,
                    });
                }
            }
        }
        // Downward model-space centroid first, then minimize horizontal displacement.
        // Do not automatically bake an axis: the artist still confirms calibration.
        result.sort_by(|a, b| {
            a.centroid_delta[1]
                .total_cmp(&b.centroid_delta[1])
                .then_with(|| {
                    (a.centroid_delta[0].abs() + a.centroid_delta[2].abs())
                        .total_cmp(&(b.centroid_delta[0].abs() + b.centroid_delta[2].abs()))
                })
        });
        Ok(result)
    }

    /// Extract one coherent native opening pose from a known semantic
    /// FACE_MOUSETALK clip. All mouth bones are sampled from the same frame.
    /// Measure each candidate's facial-only delta on the decoded actor frame
    /// zero, not on facial clip staging body poses. The strongest composed
    /// vertical deformation is a proxy, not a phoneme or independent bone max.
    pub fn native_face(&self, clip: &ClipInfo) -> io::Result<crate::dialogue::NativeFace> {
        use crate::dialogue::{mouth_candidates, NativeFace, NativeFaceBone};
        let tape = self
            .tape
            .as_ref()
            .ok_or_else(|| bad("RF2 animation tape absent"))?;
        if clip.first >= tape.frames()
            || clip.last >= tape.frames()
            || clip.first == clip.last
            || clip.first.abs_diff(clip.last) > 240
        {
            return Err(bad("Original facial clip has invalid frame range"));
        }
        let info = tape.bone_info();
        let candidates = mouth_candidates(&info, &self.bone_subtree_influence_counts());
        let jaw = candidates
            .first()
            .ok_or_else(|| bad("No weighted mouth/jaw bones on this original RF2"))?;
        let mut mouth = vec![false; info.len()];
        for b in &candidates {
            mouth[b.bone] = true;
        }
        let mut face_subtree = mouth.clone();
        let mut jaw_subtree = vec![false; info.len()];
        jaw_subtree[jaw.bone] = true;
        for i in 0..info.len() {
            if let Some(p) = info[i].1.filter(|p| *p < i) {
                let parent_face = face_subtree[p];
                let parent_jaw = jaw_subtree[p];
                face_subtree[i] |= parent_face;
                jaw_subtree[i] |= parent_jaw;
            }
        }
        let (_, neutral_world) = tape.evaluate(clip.first, false, &[])?;
        let neutral_locals = candidates
            .iter()
            .map(|b| {
                face_local(&neutral_world, &info, b.bone)
                    .ok_or_else(|| bad("Invalid neutral mouth matrix"))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let (base_skin, _) = tape.evaluate(0, false, &[])?;
        let base_mesh = self.skin_with_matrices(&base_skin)?;
        // Cache fractional membership of every face vertex once. Using
        // actual native weights avoids counting unrelated skin/body geometry.
        let membership: Vec<Vec<(f64, f64)>> = self
            .skin
            .iter()
            .map(|batch| {
                batch
                    .iter()
                    .map(|v| {
                        let mut face = 0.;
                        let mut jaw = 0.;
                        for &(i, w) in &v.weights {
                            if w.is_finite() && w > 0.0001 {
                                if face_subtree.get(i).copied().unwrap_or(false) {
                                    face += w as f64;
                                }
                                if jaw_subtree.get(i).copied().unwrap_or(false) {
                                    jaw += w as f64;
                                }
                            }
                        }
                        (face, jaw)
                    })
                    .collect()
            })
            .collect();
        let mut best: Option<(f32, u16, Vec<NativeFaceBone>)> = None;
        let length = clip.first.abs_diff(clip.last);
        let signed_step = if clip.last >= clip.first { 1i32 } else { -1i32 };
        for offset in 1..=length {
            let frame = (clip.first as i32 + offset as i32 * signed_step) as u16;
            // The original FACE_ slot can use staging positions for every
            // non-face bone. Only read the mouth's LOCAL deltas from it, and
            // compose those onto frame zero of the real actor for evaluation.
            let (_, world) = tape.evaluate(frame, false, &[])?;
            let mut edits = vec![crate::rig::BoneEdit::default(); info.len()];
            let mut bones = Vec::new();
            for (bone, neutral) in candidates.iter().zip(&neutral_locals) {
                let opened = face_local(&world, &info, bone.bone)
                    .ok_or_else(|| bad("Invalid opening mouth matrix"))?;
                let full_open = native_face_delta(*neutral, opened)
                    .ok_or_else(|| bad("Original face delta cannot be represented safely"))?;
                if full_open.rotation.iter().any(|a| a.abs() > 0.03)
                    || full_open.translation.iter().any(|a| a.abs() > 0.00002)
                {
                    edits[bone.bone] = full_open;
                    bones.push(NativeFaceBone {
                        bone: bone.bone,
                        name: bone.name.clone(),
                        full_open,
                    });
                }
            }
            if bones.is_empty() {
                continue;
            }
            let (skin, _) = tape.evaluate(0, false, &edits)?;
            let mesh = self.skin_with_matrices(&skin)?;
            let mut y_deltas = Vec::new();
            let mut jaw_sum = 0.0f64;
            let mut jaw_weight = 0.0f64;
            for ((before, after), weights) in base_mesh.iter().zip(&mesh).zip(&membership) {
                for ((a, b), &(face, jaw)) in before.iter().zip(after).zip(weights) {
                    if face <= 0.0001 {
                        continue;
                    }
                    // These are actual skinned positions with matching body/head.
                    let dy = (b.position[1] - a.position[1]) as f64;
                    if !dy.is_finite() {
                        return Err(bad("Invalid native face displacement"));
                    }
                    y_deltas.push(dy as f32);
                    jaw_sum += dy * jaw;
                    jaw_weight += jaw;
                }
            }
            if y_deltas.len() < 4 {
                continue;
            }
            y_deltas.sort_by(f32::total_cmp);
            let quantile = |p: f32| y_deltas[((y_deltas.len() - 1) as f32 * p).round() as usize];
            let spread = quantile(0.9) - quantile(0.1);
            let jaw_drop = if jaw_weight > 0.0 {
                (-jaw_sum / jaw_weight).max(0.0) as f32
            } else {
                0.0
            };
            let score = spread + jaw_drop * 0.5;
            if best.as_ref().is_none_or(|(old, _, _)| score > *old) {
                best = Some((score, frame, bones));
            }
        }
        let (opening_measure, open_frame, bones) = best
            .filter(|(score, _, _)| score.is_finite() && *score >= 0.0005)
            .ok_or_else(|| {
                bad("Original face clip has no measurable composed mouth deformation")
            })?;
        let result = NativeFace {
            model_id: clip.model_id,
            clip_id: clip.clip_id,
            neutral_frame: clip.first,
            open_frame,
            opening_measure,
            bones,
        };
        if !result.valid(&info) {
            return Err(bad("Original face opening pose unsupported"));
        }
        Ok(result)
    }

    pub fn posed_vertices(&self, frame: u16) -> io::Result<Vec<Vec<Vertex>>> {
        let Some(tape) = &self.tape else {
            return Err(bad("RF2 animation tape absent"));
        };
        let m = tape.matrices(frame)?;
        self.skin_with_matrices(&m)
    }
    pub fn skin_with_matrices(&self, m: &[[[f32; 4]; 4]]) -> io::Result<Vec<Vec<Vertex>>> {
        let mut out = Vec::new();
        for (b, sv) in self.mesh.batches.iter().zip(&self.skin) {
            let mut v = b.vertices.clone();
            for (dst, s) in v.iter_mut().zip(sv) {
                let mut p = [0.; 3];
                let mut normal = [0.; 3];
                let mut wsum = 0.;
                for &(idx, w) in &s.weights {
                    if w <= 1e-6 {
                        continue;
                    }
                    let a = m.get(idx).ok_or_else(|| bad("RF2 bone palette index"))?;
                    for k in 0..3 {
                        normal[k] +=
                            (s.normal[0] * a[0][k] + s.normal[1] * a[1][k] + s.normal[2] * a[2][k])
                                * w;
                        p[k] += (s.raw[0] * a[0][k]
                            + s.raw[1] * a[1][k]
                            + s.raw[2] * a[2][k]
                            + a[3][k])
                            * w
                            / 100.;
                    }
                    wsum += w;
                }
                if wsum > 1e-6 {
                    dst.position = p.map(|x| x / wsum);
                    let n = (normal.iter().map(|v| v * v).sum::<f32>()).sqrt();
                    if n > 1e-6 {
                        dst.normal = normal.map(|v| v / n);
                    }
                }
            }
            out.push(v)
        }
        Ok(out)
    }
}

#[cfg(test)]
mod native_mouth_calibration_tests {
    use super::*;
    #[test]
    fn native_delta_reconstructs_local_rotation_and_translation() {
        let neutral = face_rotation_xyz([7., -4., 12.]);
        let edit = crate::rig::BoneEdit {
            rotation: [15., 6., -9.],
            translation: [0.02, -0.01, 0.003],
        };
        let mut opened = face_mul(face_rotation_xyz(edit.rotation), neutral);
        for k in 0..3 {
            opened[3][k] = neutral[3][k] + edit.translation[k] as f64;
        }
        let got = native_face_delta(neutral, opened).unwrap();
        for k in 0..3 {
            assert!((got.rotation[k] - edit.rotation[k]).abs() < 0.0001);
            assert!((got.translation[k] - edit.translation[k]).abs() < 0.0001);
        }
    }
    #[test]
    #[ignore = "requires original SDK RF2 + QRC"]
    fn sdk_native_face_pose_reconstructs_and_keeps_body() {
        let g = GameRoot::detect().expect("installed original SDK root");
        let catalog = crate::asset::Catalog {
            assets: crate::asset::parse_animations(&fs::read(g.0.join("resource.qrc")).unwrap())
                .unwrap(),
            ..Default::default()
        };
        let ix = ActorModel::material_index(&g);
        for (file, mid) in [
            ("rf2/actors/KIR_CIA.RF2", 124),
            ("rf2/actors/KIR_GIRL_1.RF2", 13),
            ("rf2/actors/KIR_OFFICIALSOLDIER.RF2", 95),
        ] {
            let clip = crate::asset::face_talk_clip(&catalog, file, Some(mid)).unwrap();
            let model = ActorModel::load_indexed(
                &g,
                ModelRef {
                    rf2: file.into(),
                    skin: None,
                    model_id: None,
                },
                &ix,
            )
            .unwrap();
            let face = model.native_face(&clip).unwrap();
            let tape = model.tape.as_ref().unwrap();
            let info = tape.bone_info();
            let mut edits = vec![crate::rig::BoneEdit::default(); info.len()];
            let mut is_face = vec![false; info.len()];
            for b in &face.bones {
                edits[b.bone] = b.full_open;
                is_face[b.bone] = true;
            }
            assert!(face.bones.len() >= 2, "{file}");
            let neutral = tape.evaluate(face.neutral_frame, false, &[]).unwrap().1;
            let opened = tape.evaluate(face.open_frame, false, &[]).unwrap().1;
            let rebuilt = tape.evaluate(face.neutral_frame, false, &edits).unwrap().1;
            let body_base = tape.evaluate(0, false, &[]).unwrap().1;
            let body_composed = tape.evaluate(0, false, &edits).unwrap().1;
            for i in 0..info.len() {
                if is_face[i] {
                    let a = face_local(&opened, &info, i).unwrap();
                    let b = face_local(&rebuilt, &info, i).unwrap();
                    assert!(
                        (0..4).all(|j| (0..4).all(|k| (a[j][k] - b[j][k]).abs() < 0.006)),
                        "{file}: local bone {i}"
                    );
                }
            }
            for i in 0..info.len() {
                if let Some(parent) = info[i].1.filter(|p| *p < i) {
                    let inherited = is_face[parent];
                    is_face[i] |= inherited;
                }
                if !is_face[i] {
                    assert_eq!(
                        neutral[i], rebuilt[i],
                        "{file}: unrelated staging body bone changed {i}"
                    );
                    assert_eq!(
                        body_base[i], body_composed[i],
                        "{file}: actor frame-zero body bone changed {i}"
                    );
                }
            }
            println!(
                "{file}: native #{} frames {} -> {}, {} mouth bones, composed opening metric {:.4} m",
                face.clip_id,
                face.neutral_frame,
                face.open_frame,
                face.bones.len(),
                face.opening_measure
            );
        }
        let aztech = ActorModel::load_indexed(
            &g,
            ModelRef {
                rf2: "rf2/actors/ACT_AZTECH.RF2".into(),
                skin: None,
                model_id: None,
            },
            &ix,
        )
        .unwrap();
        let clip =
            crate::asset::face_talk_clip(&catalog, "rf2/actors/act_aztech.rf2", Some(147)).unwrap();
        assert!(
            aztech.native_face(&clip).is_err(),
            "semantic clip alone is not a mouth rig"
        );
    }
    #[test]
    #[ignore = "requires installed original SDK RF2 files"]
    fn sdk_mouth_calibration() {
        let g = GameRoot::detect().expect("installed SDK root");
        let ix = ActorModel::material_index(&g);
        for (file, expected, expected_count) in [
            ("rf2/actors/KIR_HERO.RF2", 16usize, 390usize),
            ("rf2/actors/KIR_GIRL_1.RF2", 39, 135),
            ("rf2/actors/KIR_CIA.RF2", 7, 159),
        ] {
            let model = ActorModel::load_indexed(
                &g,
                ModelRef {
                    rf2: file.into(),
                    skin: None,
                    model_id: None,
                },
                &ix,
            )
            .unwrap();
            let info = model.tape.as_ref().unwrap().bone_info();
            let counts = model.bone_subtree_influence_counts();
            let candidates = crate::dialogue::mouth_candidates(&info, &counts);
            let jaw = candidates.first().expect("weighted native mouth");
            // SDK exact records; some retail revisions have different mesh topology.
            if g.0.to_string_lossy().to_ascii_lowercase().contains("sdk") {
                assert_eq!(jaw.bone, expected, "{file}");
                assert_eq!(jaw.influenced_vertices, expected_count, "{file}");
            }
            let probes = model.mouth_axis_calibration(jaw.bone, 18.).unwrap();
            assert_eq!(probes.len(), 6);
            assert!(
                probes
                    .iter()
                    .any(|p| p.moved_vertices > 0 && p.max_displacement > 0.001),
                "{file}"
            );
            assert!(probes
                .iter()
                .all(|p| p.moved_vertices <= jaw.influenced_vertices));
            println!(
                "{file}: jaw {} {} weighted vertices, actual axis probes {:?}",
                jaw.bone, jaw.influenced_vertices, probes
            );
        }
        let aztech = ActorModel::load_indexed(
            &g,
            ModelRef {
                rf2: "rf2/actors/ACT_AZTECH.RF2".into(),
                skin: None,
                model_id: None,
            },
            &ix,
        )
        .unwrap();
        let info = aztech.tape.as_ref().unwrap().bone_info();
        assert!(
            crate::dialogue::mouth_candidates(&info, &aztech.bone_subtree_influence_counts())
                .is_empty()
        );
    }
}
