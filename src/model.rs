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
pub struct ActorModel {
    pub source: ModelRef,
    pub mesh: MeshScene,
    skin: Vec<Vec<SkinVertex>>,
    model_parts: Vec<ModelParts>,
    triangle_groups: Vec<Vec<u32>>,
    pub tape: Option<PoseTape>,
}
impl ActorModel {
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
