//! Native cinematic actor RF2 writer. Copies original render mesh, weights, bind matrices,
//! hit mesh and skeleton groups byte-for-byte; only animation tracks and frame-dependent
//! auxiliary sections are regenerated (plus an independent unweighted PORT_ZERO, if present). No native game files are modified by this module.
use crate::{
    asset::{safe_relative, GameRoot},
    cutscene::{encode_position, encode_quaternion, pack_track, SceneAnchor},
    model::ActorModel,
    project::Track,
};
use encoding_rs::WINDOWS_1251;
use std::{collections::BTreeMap, fs, io};
use windows_numerics::Matrix4x4;

pub type BoneMatrix = [[f32; 4]; 4];
type M = [[f64; 4]; 4];
const HEADER: usize = 0x5a;
const MAX_SAMPLE_BYTES: usize = 128 * 1024 * 1024;
fn err(s: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s.into())
}
fn bytes(d: &[u8], p: usize, n: usize) -> io::Result<&[u8]> {
    d.get(p..p.checked_add(n).ok_or_else(|| err("RF2 offset overflow"))?)
        .ok_or_else(|| err("RF2 section truncated"))
}
fn u16(d: &[u8], p: usize) -> io::Result<u16> {
    Ok(u16::from_le_bytes(bytes(d, p, 2)?.try_into().unwrap()))
}
fn u32(d: &[u8], p: usize) -> io::Result<u32> {
    Ok(u32::from_le_bytes(bytes(d, p, 4)?.try_into().unwrap()))
}
fn put32(d: &mut [u8], p: usize, v: usize) -> io::Result<()> {
    let v = u32::try_from(v).map_err(|_| err("RF2 size exceeds 32 bits"))?;
    d[p..p + 4].copy_from_slice(&v.to_le_bytes());
    Ok(())
}
fn identity() -> M {
    std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1. } else { 0. }))
}
fn mul(a: M, b: M) -> M {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| a[i][k] * b[k][j]).sum()))
}
fn inverse(m: M) -> io::Result<M> {
    if m.iter().flatten().any(|v| !v.is_finite())
        || (m[3][3] - 1.).abs() > 0.001
        || (0..3).any(|i| m[i][3].abs() > 0.001)
    {
        return Err(err("RF2 matrix is not affine"));
    }
    let (a, b, c) = (m[0][0], m[0][1], m[0][2]);
    let (d, e, f) = (m[1][0], m[1][1], m[1][2]);
    let (g, h, i) = (m[2][0], m[2][1], m[2][2]);
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if !det.is_finite() || det.abs() < 1e-10 {
        return Err(err("RF2 singular bind or bone matrix"));
    }
    let mut r = [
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
    for k in 0..3 {
        r[3][k] = -(0..3).map(|j| m[3][j] * r[j][k]).sum::<f64>();
    }
    Ok(r)
}
fn quaternion(m: M) -> io::Result<[f64; 4]> {
    // Native RF2 positions + quaternions cannot encode scale, shear or reflection.
    let mut r = [[0.; 3]; 3];
    for i in 0..3 {
        let norm = (0..3).map(|j| m[i][j] * m[i][j]).sum::<f64>().sqrt();
        if !norm.is_finite() || (norm - 1.).abs() > 0.004 {
            return Err(err("RF2 bone transform requires unsupported scale"));
        }
        for j in 0..3 {
            r[i][j] = m[i][j] / norm;
        }
    }
    for i in 0..3 {
        for j in 0..i {
            let d = (0..3).map(|k| r[i][k] * r[j][k]).sum::<f64>();
            if d.abs() > 0.004 {
                return Err(err("RF2 bone transform requires unsupported shear"));
            }
        }
    }
    let d = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
        - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
        + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
    if d < 0.99 {
        return Err(err("RF2 bone transform requires unsupported reflection"));
    }
    // Inverse of rf2::mat(), matching the original stored quaternion matrix orientation.
    let trace = r[0][0] + r[1][1] + r[2][2];
    Ok(if trace > 0. {
        let s = (trace + 1.).sqrt() * 2.;
        [
            (r[2][1] - r[1][2]) / s,
            (r[0][2] - r[2][0]) / s,
            (r[1][0] - r[0][1]) / s,
            s * 0.25,
        ]
    } else if r[0][0] > r[1][1] && r[0][0] > r[2][2] {
        let s = (1. + r[0][0] - r[1][1] - r[2][2]).max(0.).sqrt() * 2.;
        [
            s * 0.25,
            (r[0][1] + r[1][0]) / s,
            (r[0][2] + r[2][0]) / s,
            (r[2][1] - r[1][2]) / s,
        ]
    } else if r[1][1] > r[2][2] {
        let s = (1. + r[1][1] - r[0][0] - r[2][2]).max(0.).sqrt() * 2.;
        [
            (r[0][1] + r[1][0]) / s,
            s * 0.25,
            (r[1][2] + r[2][1]) / s,
            (r[0][2] - r[2][0]) / s,
        ]
    } else {
        let s = (1. + r[2][2] - r[0][0] - r[1][1]).max(0.).sqrt() * 2.;
        [
            (r[0][2] + r[2][0]) / s,
            (r[1][2] + r[2][1]) / s,
            s * 0.25,
            (r[1][0] - r[0][1]) / s,
        ]
    })
}
#[derive(Debug)]
pub struct NativeActorFile {
    pub name: String,
    pub data: Vec<u8>,
}
/// Convert a renderer bone matrix into native cell-local cm, preserving rotation rows.
pub fn native_bone_matrix(anchor: &SceneAnchor, m: Matrix4x4) -> BoneMatrix {
    let x = anchor.native_direction([m.M11, m.M12, m.M13]);
    let y = anchor.native_direction([m.M21, m.M22, m.M23]);
    let z = anchor.native_direction([m.M31, m.M32, m.M33]);
    let p = anchor.native_point([m.M41, m.M42, m.M43]);
    [
        [x[0], x[1], x[2], m.M14],
        [y[0], y[1], y[2], m.M24],
        [z[0], z[1], z[2], m.M34],
        [p[0], p[1], p[2], m.M44],
    ]
}
/// Match the editor's original SKN variant1 substitution: rename material records, do not
/// copy, synthesize or modify MAT/texture files. Missing and malformed paths are errors.
pub fn read_skin_map(
    game: &GameRoot,
    relative: Option<&str>,
) -> io::Result<BTreeMap<String, String>> {
    let Some(relative) = relative else {
        return Ok(BTreeMap::new());
    };
    let p = relative.replace('\\', "/");
    if !safe_relative(&p)
        || !p.to_ascii_lowercase().starts_with("skin/")
        || !p.to_ascii_lowercase().ends_with(".skn")
    {
        return Err(err("Unsafe native SKN path"));
    }
    let raw = fs::read(game.0.join(&p))?;
    let text = WINDOWS_1251.decode(&raw).0;
    let mut active = true;
    let mut result = BTreeMap::new();
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            active = l.eq_ignore_ascii_case("[variant1]");
            continue;
        }
        if active {
            let mut fields = l.split_whitespace();
            if let (Some(a), Some(b)) = (fields.next(), fields.next()) {
                result.insert(a.to_ascii_uppercase(), b.to_owned());
            }
        }
    }
    Ok(result)
}
/// Preflight semantic restrictions that cannot be represented losslessly in native RF2 tracks.
/// Source SKN substitution is supported, per-batch MAT/texture overrides and dynamic visibility are not.
pub fn validate_track(track: &Track, model: &ActorModel, duration: f32) -> io::Result<()> {
    if !duration.is_finite() || duration < 0. || track.start > 0.001 || track.end + 0.001 < duration
    {
        return Err(err(format!(
            "{}: дорожка появляется или исчезает внутри ролика. RF2 пока поддерживает только непрерывную видимость актёра. Для этой сцены используйте видеоэкспорт или постановку без исчезновения объектов.",
            track.name
        )));
    }
    if track.rig.materials.len() > 0 {
        return Err(err(format!(
            "{}: material/texture override is not a native SKN",
            track.name
        )));
    }
    if !track
        .actor
        .as_ref()
        .is_some_and(|t| (t.scale - 1.).abs() < 0.0001)
        || track
            .actor_keys
            .iter()
            .any(|k| !k.transform.scale.is_finite() || (k.transform.scale - 1.).abs() >= 0.0001)
    {
        return Err(err(format!(
            "{}: native per-bone tracks cannot store actor scale",
            track.name
        )));
    }
    if model.tape.is_none() || model.mesh.triangles == 0 || model.mesh.missing_mat > 0 {
        return Err(err(format!(
            "{}: missing original skeleton/mesh/material",
            track.name
        )));
    }
    let check = |clip| {
        let parts = model.visible_parts(clip);
        model
            .mesh
            .batches
            .iter()
            .enumerate()
            .all(|(i, b)| model.visible_indices(i, parts).len() == b.indices.len())
    };
    if track.rig.rest {
        if !check(None) {
            return Err(err(format!(
                "{}: RF2 rest visibility mask hides source mesh parts",
                track.name
            )));
        }
    } else if track.segments.is_empty() {
        if !check(track.animation.as_ref()) {
            return Err(err(format!(
                "{}: RF2 clip visibility mask hides source mesh parts",
                track.name
            )));
        }
    } else {
        if track.segments.first().is_some_and(|s| s.start > 0.001) && !check(None) {
            return Err(err(format!(
                "{}: RF2 visibility before first clip differs",
                track.name
            )));
        }
        for segment in &track.segments {
            if !check(Some(&segment.clip)) {
                return Err(err(format!(
                    "{}: native actor export cannot bake QRC part-mask switching",
                    track.name
                )));
            }
        }
    }
    Ok(())
}
struct Bone {
    header: usize,
    parent: Option<usize>,
    name: String,
    bind_inverse: M,
}
struct Layout {
    off: [usize; 7],
    bones: Vec<Bone>,
    matrix_start: usize,
    mesh_end: usize,
    hit_end: usize,
    part_end: usize,
    zero_port: Option<usize>,
}
fn layout(d: &[u8]) -> io::Result<Layout> {
    if d.len() < HEADER
        || !matches!(u16(d, 0)?, 0x4568 | 0x4569)
        || !matches!(d[2], 5 | 6)
        || u16(d, 4)? == 0
    {
        return Err(err("Unsupported source RF2 actor version"));
    }
    let mut off = [0; 7];
    for (i, o) in off.iter_mut().enumerate() {
        *o = u32(d, 6 + i * 4)? as usize;
        if *o > d.len() {
            return Err(err("RF2 source section offset"));
        }
    }
    let [mat, skel, mesh, movement, hit, parts, coll] = off;
    if mat < HEADER || skel <= mat || mesh <= skel || mesh >= d.len() {
        return Err(err("RF2 source missing materials/skeleton/mesh"));
    }
    let mesh_end = mesh
        .checked_add(4)
        .and_then(|v| v.checked_add(u32(d, mesh).ok()? as usize))
        .ok_or_else(|| err("RF2 mesh size overflow"))?;
    if mesh_end > d.len()
        || mesh_end <= mesh + 4
        || hit < mesh_end
        || hit > d.len()
        || coll < hit
        || coll > d.len()
        || ((movement != 0 && movement != d.len()) && (movement != mesh_end || movement > hit))
        || ((parts != 0 && parts != d.len()) && (parts < hit || parts > coll))
    {
        return Err(err("RF2 source section order unsupported"));
    }
    if hit == 0 || coll == 0 || coll + 2 > d.len() {
        return Err(err("RF2 source missing hit/collision section"));
    }
    let hit_end = if parts > 0 && parts < d.len() {
        parts
    } else {
        coll
    };
    let part_end = coll;
    let n = d[skel] as usize;
    if n == 0 || n > 250 {
        return Err(err("RF2 skeleton count"));
    }
    let mut headers = vec![];
    let mut p = skel + 1;
    for index in 0..n {
        let h = bytes(d, p, 27)?;
        let name = WINDOWS_1251
            .decode(&h[..20])
            .0
            .trim_end_matches('\0')
            .to_owned();
        let parent = if h[20] == 255 {
            None
        } else {
            let v = h[20] as usize;
            if v >= index {
                return Err(err("RF2 bone parent order"));
            }
            Some(v)
        };
        headers.push((p, parent, name));
        p = p
            .checked_add(27)
            .and_then(|x| x.checked_add(u32(d, p + 23).ok()? as usize))
            .ok_or_else(|| err("RF2 animation size overflow"))?;
        if p > mesh {
            return Err(err("RF2 animation exceeds skeleton"));
        }
    }
    if p + n * 134 != mesh {
        return Err(err("RF2 source skeleton matrix/LOD layout unsupported"));
    }
    let matrix_start = p;
    let mut bones = vec![];
    for (i, (header, parent, name)) in headers.into_iter().enumerate() {
        let mut m = [[0.; 4]; 4];
        for r in 0..4 {
            for c in 0..4 {
                m[r][c] =
                    f32::from_bits(u32(d, matrix_start + i * 128 + 64 + (r * 4 + c) * 4)?) as f64;
            }
        }
        bones.push(Bone {
            header,
            parent,
            name,
            bind_inverse: inverse(m)?,
        });
    }
    let zero_port = bones
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case("PORT_ZERO"));
    if let Some(z) = zero_port {
        if bones[z].parent.is_some() || bones.iter().any(|b| b.parent == Some(z)) {
            return Err(err("Native PORT_ZERO is not an independent root"));
        }
        // A PORT_ZERO must also be absent from original gameplay hitmesh references.
        let count = u16(d, hit)? as usize;
        let mut h = hit + 2;
        for _ in 0..count {
            if u16(d, h + 1)? as usize == z {
                return Err(err("Native PORT_ZERO referenced by source hitmesh"));
            }
            let nt = u16(d, h + 3)? as usize;
            let nv = u16(d, h + 5)? as usize;
            h = h
                .checked_add(7 + nt * 6 + nv * 12)
                .ok_or_else(|| err("RF2 hitmesh overflow"))?;
            if h > hit_end {
                return Err(err("RF2 source hitmesh truncated"));
            }
        }
    }
    // Validate original base and LOD streams. Native PORT_ZERO offset is subtracted at runtime;
    // it may be neutralized only if no source mesh palette references that port.
    let mut q = mesh + 4 + 22;
    let mut batches = 0;
    let nlod = u16(d, mesh + 4 + 20)? as usize;
    if nlod > 64 {
        return Err(err("RF2 mesh LOD count"));
    }
    for (kind, stride) in [36usize, 44, 40, 48, 44, 52].into_iter().enumerate() {
        let count = u16(d, mesh + 4 + 6 + 2 * kind)? as usize;
        batches += count;
        for _ in 0..count {
            let h = bytes(d, q, 42)?;
            q += 42;
            let pal_len = h[12] as usize;
            if pal_len > 25 {
                return Err(err("RF2 mesh palette count"));
            }
            if let Some(z) = zero_port {
                if h[13..13 + pal_len].contains(&(z as u8)) {
                    return Err(err("Native PORT_ZERO is referenced by source mesh"));
                }
            }
            let nv = u16(h, 8)? as usize;
            let nt = u16(h, 10)? as usize;
            q = q
                .checked_add(nv * stride + nt * 6)
                .ok_or_else(|| err("RF2 mesh size overflow"))?;
            if q > mesh_end {
                return Err(err("RF2 source mesh truncated"));
            }
        }
    }
    if batches == 0 {
        return Err(err("RF2 actor has no original mesh"));
    }
    for _ in 0..nlod {
        for _ in 0..batches {
            let h = bytes(d, q, 42)?;
            if let Some(z) = zero_port {
                let len = h[12] as usize;
                if len > 25 || h[13..13 + len].contains(&(z as u8)) {
                    return Err(err("Native PORT_ZERO referenced in source LOD"));
                }
            }
            q = q
                .checked_add(42 + u16(h, 10)? as usize * 6)
                .ok_or_else(|| err("RF2 LOD overflow"))?;
            if q > mesh_end {
                return Err(err("RF2 LOD truncated"));
            }
        }
    }
    if q != mesh_end {
        return Err(err("RF2 source mesh length mismatch"));
    }
    Ok(Layout {
        off,
        bones,
        matrix_start,
        mesh_end,
        hit_end,
        part_end,
        zero_port,
    })
}
fn material_section(
    d: &[u8],
    l: &Layout,
    skin_map: &BTreeMap<String, String>,
) -> io::Result<Vec<u8>> {
    let mat = l.off[0];
    let end = l.off[1];
    if skin_map.is_empty() {
        return Ok(d[mat..end].to_vec());
    }
    let count = u16(d, mat)?;
    let mut out = count.to_le_bytes().to_vec();
    let mut p = mat + 2;
    for _ in 0..count {
        let len = *d.get(p).ok_or_else(|| err("RF2 material length"))? as usize;
        let raw = bytes(d, p + 1, len)?;
        p += 1 + len;
        if p > end {
            return Err(err("RF2 material table truncated"));
        }
        let name = WINDOWS_1251
            .decode(raw)
            .0
            .trim_end_matches('\0')
            .to_ascii_uppercase();
        if let Some(replacement) = skin_map.get(&name) {
            let (v, _, bad) = WINDOWS_1251.encode(replacement);
            if bad || v.is_empty() || v.len() > 254 || v.contains(&0) {
                return Err(err("RF2 invalid original SKN replacement material name"));
            }
            out.push((v.len() + 1) as u8);
            out.extend_from_slice(&v);
            out.push(0);
        } else {
            out.push(len as u8);
            out.extend_from_slice(raw);
        }
    }
    out.extend_from_slice(&d[p..end]);
    Ok(out)
}
fn compact_keys(frames: u16, values: &[[u8; 6]]) -> (Vec<u16>, Vec<[u8; 6]>) {
    // A held value needs both boundaries when adjacent samples differ. Do not lose stepped holds.
    let mut k = vec![0];
    let mut v = vec![values[0]];
    for i in 1..values.len().saturating_sub(1) {
        if values[i] != values[i - 1] || values[i] != values[i + 1] {
            k.push(i as u16);
            v.push(values[i]);
        }
    }
    if frames > 1 {
        k.push(frames - 1);
        v.push(values[values.len() - 1]);
    }
    (k, v)
}
/// Decode the native position key exactly as RF2 does, so the skeleton's
/// local origin is shifted by the *quantized* PORT_ZERO displacement.
fn decoded_position(key: [u8; 6]) -> [f64; 3] {
    std::array::from_fn(|i| {
        let u = u16::from_le_bytes([key[2 * i], key[2 * i + 1]]);
        let e = ((u >> 10) & 31) as i32;
        let sh = 10 - e;
        let mut m = (u & 1023) as u32;
        if sh >= 1 {
            m >>= sh;
        } else {
            m <<= -sh;
        }
        if e > 0 {
            m |= 1u32 << e;
        }
        m as f64 * if u & 0x8000 != 0 { -0.001 } else { 0.001 }
    })
}

/// Native renderer subtracts PORT_ZERO from the cell transform; its origin
/// is also used to position/light/cull the actor. Preserve a compact skeleton
/// around its actual root instead of putting the entire cell displacement in
/// every bone, which makes the model disappear in the original game.
fn recenter_native_pose(world: &mut [M], zero: usize, root: usize) -> io::Result<()> {
    let desired = std::array::from_fn(|k| -world[root][3][k]);
    let port = decoded_position(encode_position(desired)?);
    for (i, m) in world.iter_mut().enumerate() {
        if i == zero {
            *m = identity();
            for k in 0..3 {
                m[3][k] = port[k];
            }
        } else {
            for k in 0..3 {
                m[3][k] += port[k];
            }
        }
    }
    Ok(())
}

/// Bake fully sampled, native cell-local bone global poses (cm), starting at the selected
/// cutscene frame. Before/after the authored interval, hold its first/last pose.
/// `total_frames` is the RF2 header's total tape count, matching the native camera tape.
/// This does not write files and does not launch the game.
pub fn bake_actor(
    name: &str,
    source: &[u8],
    first: u16,
    total_frames: u16,
    native_world_frames: &[Vec<BoneMatrix>],
    skin_map: &BTreeMap<String, String>,
) -> io::Result<NativeActorFile> {
    if name.is_empty()
        || !name.to_ascii_lowercase().ends_with(".rf2")
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
        || name.contains("..")
        || matches!(
            name.to_ascii_uppercase().as_str(),
            "CAMERA.RF2" | "EVENTS.RF2"
        )
    {
        return Err(err("Invalid native actor RF2 filename"));
    }
    if total_frames == 0
        || native_world_frames.is_empty()
        || first as usize + native_world_frames.len() > total_frames as usize
    {
        return Err(err("Native actor export frame range exceeds camera tape"));
    }
    let l = layout(source)?;
    let n = l.bones.len();
    let source_frames = u16(source, 4)?;
    let [_, _, _, movement, hit, _, coll] = l.off;
    // Stock cutscene actors can be one frame shorter than the camera.
    // In a same-timing edit, retain native movement and PORT_ZERO as authored.
    // Original Xenus proved that replacing these sections can make actors
    // invisible even when the editor reconstructs their correct bone poses.
    let preserve_native_services = l.zero_port.is_some()
        && source_frames >= 3
        && (total_frames == source_frames || total_frames == source_frames.saturating_add(1))
        && movement > 0
        && movement < hit
        && matches!(hit - movement, v if v == source_frames as usize * 12 || v == source_frames as usize * 24);
    let frame_count = if preserve_native_services {
        source_frames
    } else {
        total_frames
    };
    let original_tape = if preserve_native_services {
        Some(crate::rf2::PoseTape::read(source)?)
    } else {
        None
    };
    if (total_frames as usize).saturating_mul(n).saturating_mul(64) > MAX_SAMPLE_BYTES
        || native_world_frames.iter().any(|f| f.len() != n)
    {
        return Err(err(
            "Actor export pose dimensions exceed bound or do not match native skeleton",
        ));
    }
    let mut pos = vec![Vec::<[u8; 6]>::with_capacity(frame_count as usize); n];
    let mut rot = pos.clone();
    for frame in 0..frame_count {
        let i = (frame as usize)
            .saturating_sub(first as usize)
            .min(native_world_frames.len() - 1);
        let mut world = native_world_frames[i]
            .iter()
            .map(|m| m.map(|r| r.map(|v| v as f64)))
            .collect::<Vec<_>>();
        if let Some(z) = l.zero_port {
            if let Some(tape) = &original_tape {
                let (_, original) = tape.evaluate(frame.min(tape.frames() - 1), false, &[])?;
                let port = original[z][3].map(|v| v as f64 * 100.);
                for (i, m) in world.iter_mut().enumerate() {
                    if i == z {
                        *m = original[z].map(|row| row.map(|v| v as f64));
                        for k in 0..3 {
                            m[3][k] = port[k];
                        }
                    } else {
                        // Editor bone pose is already in native cell coordinates.
                        // Native renderer subtracts the source port again.
                        for k in 0..3 {
                            m[3][k] += port[k];
                        }
                    }
                }
            } else {
                let root = l
                    .bones
                    .iter()
                    .enumerate()
                    .find(|(i, b)| *i != z && b.parent.is_none())
                    .map(|(i, _)| i)
                    .ok_or_else(|| err("Native actor has no independent skeleton root"))?;
                recenter_native_pose(&mut world, z, root)?;
            }
        }
        let mut inv = Vec::with_capacity(n);
        for m in &world {
            inv.push(inverse(*m)?);
        }
        for (bone, b) in l.bones.iter().enumerate() {
            if preserve_native_services && l.zero_port == Some(bone) {
                continue; // exact original compressed port tracks below
            }
            let local = if let Some(parent) = b.parent {
                mul(world[bone], inv[parent])
            } else {
                world[bone]
            };
            let rt = if l.zero_port == Some(bone) {
                // PORT_ZERO uses an identity bind; its animated translation
                // is the cell-local placement used by the original renderer.
                world[bone]
            } else {
                mul(local, b.bind_inverse)
            };
            let q = quaternion(rt)
                .map_err(|e| err(format!("{name} bone {} at frame {frame}: {e}", b.name)))?;
            pos[bone].push(encode_position([rt[3][0], rt[3][1], rt[3][2]])?);
            rot[bone].push(encode_quaternion(q)?);
        }
    }
    let [mat, skel, mesh, movement, hit, parts, _coll] = l.off;
    let mut out = source[..mat].to_vec();
    let mut new = [0usize; 7];
    new[0] = out.len();
    out.extend(material_section(source, &l, skin_map)?);
    new[1] = out.len();
    out.push(n as u8);
    for (i, b) in l.bones.iter().enumerate() {
        if preserve_native_services && l.zero_port == Some(i) {
            let size = u32(source, b.header + 23)? as usize;
            out.extend_from_slice(bytes(source, b.header, 27 + size)?);
            continue;
        }
        let (mut k, mut p) = compact_keys(frame_count, &pos[i]);
        let (mut kr, mut r) = compact_keys(frame_count, &rot[i]);
        // Original stock constant tracks carry at least three keys.
        if preserve_native_services && frame_count >= 3 {
            let mid = frame_count / 2;
            if k.len() == 2 {
                k.insert(1, mid);
                p.insert(1, pos[i][mid as usize]);
            }
            if kr.len() == 2 {
                kr.insert(1, mid);
                r.insert(1, rot[i][mid as usize]);
            }
        }
        let mut tracks = pack_track(frame_count, &k, &p)?;
        tracks.extend(pack_track(frame_count, &kr, &r)?);
        out.extend_from_slice(&source[b.header..b.header + 23]);
        out.extend_from_slice(
            &(u32::try_from(tracks.len()).map_err(|_| err("RF2 track too large"))?).to_le_bytes(),
        );
        out.extend(tracks);
    }
    // Preserve every skinning A/bind matrix and all six bone LOD tables. Only the
    // independent unweighted PORT_ZERO (already proven absent from mesh/LOD/hitmesh)
    // has identity bind matrices; placement is carried in its animated position.
    // Quantized recentering preserves the authored effective world pose.
    let matrix_start = out.len();
    out.extend_from_slice(&source[l.matrix_start..mesh]);
    if let Some(z) = l.zero_port.filter(|_| !preserve_native_services) {
        let m = identity();
        for a in 0..2 {
            for r in 0..4 {
                for c in 0..4 {
                    let p = matrix_start + z * 128 + a * 64 + 4 * (r * 4 + c);
                    out[p..p + 4].copy_from_slice(&(m[r][c] as f32).to_le_bytes());
                }
            }
        }
    }
    new[2] = out.len();
    out.extend_from_slice(&source[mesh..l.mesh_end]);
    if movement != 0 && movement < source.len() {
        new[3] = out.len();
        if preserve_native_services {
            out.extend_from_slice(&source[movement..hit]);
        } else {
            out.resize(out.len() + frame_count as usize * 12, 0);
        }
    }
    new[4] = out.len();
    out.extend_from_slice(&source[hit..l.hit_end]);
    if parts != 0 && parts < source.len() {
        new[5] = out.len();
        out.extend_from_slice(&source[parts..l.part_end]);
    }
    new[6] = out.len();
    if preserve_native_services {
        out.extend_from_slice(&source[coll..]);
    } else {
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out[4..6].copy_from_slice(&frame_count.to_le_bytes());
    for (i, o) in new.into_iter().enumerate() {
        put32(&mut out, 6 + 4 * i, o)?;
    }
    // Self-parse the new skeleton before returning. Original material/mesh assets are not copied
    // separately; package deployment still requires the installed game.
    let tape = crate::rf2::PoseTape::read(&out)?;
    if tape.frames() != frame_count || tape.bones() != n {
        return Err(err("Baked RF2 self-check failed"));
    }
    debug_assert!(skel < mesh);
    Ok(NativeActorFile {
        name: name.to_owned(),
        data: out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn norm(a: [f32; 3], b: [f32; 3]) -> f32 {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).powi(2))
            .sum::<f32>()
            .sqrt()
    }
    #[test]
    fn native_cell_matrix_undoes_origin_and_quarter_turn() {
        let anchor = SceneAnchor {
            smid: 3594,
            offset: [200., 73., -200.],
            rotation: 1,
        };
        let m = Matrix4x4 {
            M11: 0.,
            M12: 0.,
            M13: -1.,
            M14: 0.,
            M21: 0.,
            M22: 1.,
            M23: 0.,
            M24: 0.,
            M31: 1.,
            M32: 0.,
            M33: 0.,
            M34: 0.,
            M41: 203.,
            M42: 75.,
            M43: -201.,
            M44: 1.,
        };
        let n = native_bone_matrix(&anchor, m);
        assert!(norm([n[3][0], n[3][1], n[3][2]], [100., 200., 300.]) < 0.001);
        assert!(norm([n[0][0], n[0][1], n[0][2]], [1., 0., 0.]) < 1e-5);
    }
    #[test]
    fn native_actor_recentering_preserves_cell_pose_at_large_coordinates() {
        let mut pose = [identity(), identity(), identity()];
        pose[1][3] = [1612.5, 10379.3, 804.5, 1.];
        pose[2][3] = [1620., 10490., 839., 1.];
        let before = pose;
        recenter_native_pose(&mut pose, 0, 1).unwrap();
        assert!(pose[0][3][1].abs() > 10000.);
        assert!(pose[1][3][1].abs() < 9.);
        for i in 1..3 {
            for k in 0..3 {
                assert!((pose[i][3][k] - pose[0][3][k] - before[i][3][k]).abs() < 1e-8);
            }
        }
    }
    #[test]
    fn hold_key_compaction_keeps_transition_edges() {
        let a = [0; 6];
        let b = [1; 6];
        let values = [a, a, a, b, b, b, a, a];
        let (k, v) = compact_keys(8, &values);
        assert_eq!(k, [0, 2, 3, 5, 6, 7]);
        assert_eq!(v, [a, a, b, b, a, a]);
    }
    #[test]
    fn actor_bake_rejects_non_rigid_pose() {
        let m = [
            [2., 0., 0., 0.],
            [0., 2., 0., 0.],
            [0., 0., 2., 0.],
            [0., 0., 0., 1.],
        ];
        assert!(quaternion(m).is_err());
    }
    #[test]
    #[ignore = "requires original SDK RF2 asset; no game launch"]
    fn sdk_actor_bakes_pose_with_original_skin_mesh_and_binds() {
        let g = GameRoot::detect().unwrap();
        let src = fs::read(g.0.join("RF2/actors/kir_cia.rf2")).unwrap();
        let l = layout(&src).unwrap();
        let tape = crate::rf2::PoseTape::read(&src).unwrap();
        let times = [0, 5, 10, 20];
        let mut frames = vec![];
        let a = 0.37_f32;
        let (sn, cs) = a.sin_cos();
        for (f, &time) in times.iter().enumerate() {
            let (_, bones) = tape.evaluate(time, false, &[]).unwrap();
            let mut native = vec![];
            for m in bones {
                let mut r = m;
                for i in 0..4 {
                    r[i][0] = m[i][0] * cs + m[i][2] * sn;
                    r[i][2] = -m[i][0] * sn + m[i][2] * cs;
                }
                r[3][0] = r[3][0] * 100. + 1234. + f as f32 * 8.;
                r[3][1] = r[3][1] * 100. + 200.;
                r[3][2] = r[3][2] * 100. - 500.;
                native.push(r);
            }
            frames.push(native);
        }
        let skin_map = BTreeMap::new();
        let out = bake_actor("CIA.RF2", &src, 2, 8, &frames, &skin_map).unwrap();
        let baked = layout(&out.data).unwrap();
        assert_eq!(
            &src[l.off[0]..l.off[1]],
            &out.data[baked.off[0]..baked.off[1]]
        );
        assert_eq!(
            &src[l.off[2]..l.mesh_end],
            &out.data[baked.off[2]..baked.mesh_end]
        );
        assert_eq!(
            &src[l.matrix_start..l.off[2]],
            &out.data[baked.matrix_start..baked.off[2]]
        );
        assert_eq!(
            &src[l.off[4]..l.hit_end],
            &out.data[baked.off[4]..baked.hit_end]
        );
        let t = crate::rf2::PoseTape::read(&out.data).unwrap();
        assert_eq!(t.frames(), 8);
        assert_eq!(t.bone_info(), tape.bone_info());
        let mut max_error = 0_f32;
        let mut max_basis_error = 0_f32;
        for f in 0..8u16 {
            let expected = &frames[(f as usize).saturating_sub(2).min(frames.len() - 1)];
            let (_, got) = t.evaluate(f, false, &[]).unwrap();
            for (p, m) in got.iter().zip(expected) {
                max_error = max_error.max(norm(
                    [p[3][0] * 100., p[3][1] * 100., p[3][2] * 100.],
                    [m[3][0], m[3][1], m[3][2]],
                ));
                for i in 0..3 {
                    max_basis_error = max_basis_error.max(norm(
                        [p[i][0], p[i][1], p[i][2]],
                        [m[i][0], m[i][1], m[i][2]],
                    ));
                }
            }
        }
        println!("Native actor RF2 source {} -> {} bytes, world error {max_error:.4}cm, rotation basis error {max_basis_error:.5}",src.len(),out.data.len());
        assert!(
            max_error < 8.,
            "native quantization exceeded position budget"
        );
        assert!(
            max_basis_error < 0.04,
            "native quaternion quantization exceeded rotation budget"
        );
    }
    #[test]
    #[ignore = "requires original SDK cutscene actor; no game launch"]
    fn original_cutscene_same_timing_preserves_native_services() {
        let game = GameRoot::detect().unwrap();
        let src = fs::read(game.0.join("RF2/cutscenes/SCENE-12/DOCTOR.RF2")).unwrap();
        let l = layout(&src).unwrap();
        let zero = l.zero_port.unwrap();
        let tape = crate::rf2::PoseTape::read(&src).unwrap();
        let n = tape.frames();
        let mut frames = Vec::new();
        for f in 0..n {
            let (_, bones) = tape.evaluate(f, false, &[]).unwrap();
            let z = bones[zero][3];
            frames.push(
                bones
                    .into_iter()
                    .map(|mut m| {
                        for k in 0..3 {
                            m[3][k] = (m[3][k] - z[k]) * 100.;
                        }
                        m
                    })
                    .collect::<Vec<_>>(),
            );
        }
        let out = bake_actor("DOCTOR.RF2", &src, 0, n, &frames, &BTreeMap::new()).unwrap();
        let b = layout(&out.data).unwrap();
        assert_eq!(
            &src[l.matrix_start..l.off[2]],
            &out.data[b.matrix_start..b.off[2]]
        );
        assert_eq!(&src[l.off[3]..l.off[4]], &out.data[b.off[3]..b.off[4]]);
        assert_eq!(&src[l.off[2]..l.mesh_end], &out.data[b.off[2]..b.mesh_end]);
        let orig_port = l.bones[zero].header;
        let new_port = b.bones[zero].header;
        let bytes_n = 27 + u32(&src, orig_port + 23).unwrap() as usize;
        assert_eq!(
            &src[orig_port..orig_port + bytes_n],
            &out.data[new_port..new_port + bytes_n]
        );
        let actual = crate::rf2::PoseTape::read(&out.data).unwrap();
        let mut error = 0f32;
        for f in (0..n).step_by(101) {
            let (_, p) = actual.evaluate(f, false, &[]).unwrap();
            let z = p[zero][3];
            for i in 0..p.len() {
                if i == zero {
                    continue;
                }
                let effective = std::array::from_fn(|k| (p[i][3][k] - z[k]) * 100.);
                error = error.max(norm(
                    effective,
                    [
                        frames[f as usize][i][3][0],
                        frames[f as usize][i][3][1],
                        frames[f as usize][i][3][2],
                    ],
                ));
            }
        }
        println!("Original stock sections preserved; effective bone error {error:.4}cm");
        assert!(error < 8.);
    }
    #[test]
    #[ignore = "requires original SDK cutscene actor; no game launch"]
    fn original_cutscene_actor_port_zero_recenters_without_mesh_changes() {
        let game = GameRoot::detect().unwrap();
        let src = fs::read(game.0.join("RF2/cutscenes/SCENE-10/DOCTOR.RF2")).unwrap();
        let layout_src = layout(&src).unwrap();
        let zero = layout_src.zero_port.unwrap();
        let tape = crate::rf2::PoseTape::read(&src).unwrap();
        let mut frames = vec![];
        for f in [1u16, 2, 3] {
            let (_, bones) = tape.evaluate(f, false, &[]).unwrap();
            // Correct native cutscene render displacement is actor pose minus PORT_ZERO.
            let p = bones[zero][3];
            let frame = bones
                .into_iter()
                .map(|mut m| {
                    for k in 0..3 {
                        m[3][k] = (m[3][k] - p[k]) * 100.;
                    }
                    m
                })
                .collect::<Vec<_>>();
            frames.push(frame);
        }
        let out = bake_actor("DOCTOR.RF2", &src, 0, 3, &frames, &BTreeMap::new()).unwrap();
        let l = layout(&out.data).unwrap();
        assert_eq!(
            &src[layout_src.off[2]..layout_src.mesh_end],
            &out.data[l.off[2]..l.mesh_end]
        );
        let t = crate::rf2::PoseTape::read(&out.data).unwrap();
        let mut max_error = 0_f32;
        for f in 0..3 {
            let (_, got) = t.evaluate(f, false, &[]).unwrap();
            let p = got[zero][3];
            assert!(norm([p[0], p[1], p[2]], [0.; 3]) > 1.);
            for (i, (m, expected)) in got.iter().zip(&frames[f as usize]).enumerate() {
                if i == zero {
                    continue;
                }
                max_error = max_error.max(norm(
                    [
                        (m[3][0] - p[0]) * 100.,
                        (m[3][1] - p[1]) * 100.,
                        (m[3][2] - p[2]) * 100.,
                    ],
                    [expected[3][0], expected[3][1], expected[3][2]],
                ));
            }
        }
        println!("Original cutscene actor PORT_ZERO recentered; max error {max_error:.4}cm");
        assert!(max_error < 8.);
    }
}
