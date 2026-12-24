use crate::{asset::GameRoot, project::CameraKey};
use serde::Deserialize;
use std::{
    fs, io,
    path::PathBuf,
    time::{Duration, SystemTime},
};
#[derive(Debug, Clone, Deserialize)]
pub struct Actor {
    pub id: u32,
    pub sid: u32,
    pub name: String,
    pub pos: [f32; 3],
    #[serde(default)]
    pub owned: bool,
}
#[derive(Debug, Clone, Deserialize)]
pub struct Snapshot {
    pub protocol: u32,
    pub live: bool,
    pub pos: Option<[f32; 3]>,
    pub forward: Option<[f32; 3]>,
    pub hfov_deg: Option<f32>,
    pub actors: Vec<Actor>,
    #[serde(default)]
    pub armed: bool,
    #[serde(default)]
    pub owned: u32,
    #[serde(default)]
    pub last_actor: u32,
    #[serde(default)]
    pub ack: String,
    #[serde(default)]
    pub notice: String,
}
pub fn state_path(g: &GameRoot) -> PathBuf {
    g.0.join("plugins/bp-lua/save/vital_filmmaker/state.json")
}
pub fn read(g: &GameRoot) -> io::Result<Snapshot> {
    let p = state_path(g);
    let meta = fs::metadata(&p)?;
    if SystemTime::now()
        .duration_since(meta.modified()?)
        .unwrap_or(Duration::MAX)
        > Duration::from_secs(3)
    {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Данные двигателя устарели",
        ));
    }
    let s: Snapshot = serde_json::from_slice(&fs::read(p)?).map_err(io::Error::other)?;
    if !matches!(s.protocol, 1 | 2) || !s.live {
        return Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "Нет активной сцены Vital Engine",
        ));
    }
    Ok(s)
}
impl Snapshot {
    pub fn camera_key(&self, t: f32) -> Option<CameraKey> {
        Some(CameraKey {
            t,
            position: self.pos?,
            forward: self.forward?,
            hfov_deg: self.hfov_deg?,
            up: None,
            interpolation: Default::default(),
        })
    }
}

// Original backbuffer BMP (24bpp, BI_RGB) from bp-lua ui.screenshot.
// Validate all dimensions/byte lengths before passing to Win32.
#[derive(Clone, Debug)]
pub struct Frame {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
}
impl Frame {
    pub fn from_bmp(b: &[u8]) -> io::Result<Self> {
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "Повреждённый кадр Vital Engine");
        if b.len() < 54 || b.get(..2) != Some(b"BM") {
            return Err(bad());
        }
        let u32at = |p: usize| u32::from_le_bytes(b[p..p + 4].try_into().unwrap());
        let w = u32at(18) as i32;
        let h = u32at(22) as i32;
        let bits = u16::from_le_bytes(b[28..30].try_into().unwrap());
        let o = u32at(10) as usize;
        if w <= 0
            || h <= 0
            || w > 8192
            || h > 8192
            || bits != 24
            || u32at(30) != 0
            || u32at(14) < 40
            || o < 54
        {
            return Err(bad());
        }
        let row = (w as usize * 3 + 3) & !3;
        let size = row.checked_mul(h as usize).ok_or_else(bad)?;
        if size > 128 * 1024 * 1024 || o.checked_add(size).filter(|x| *x <= b.len()).is_none() {
            return Err(bad());
        }
        Ok(Self {
            width: w,
            height: h,
            pixels: b[o..o + size].to_vec(),
        })
    }
}
pub fn request_frame(g: &GameRoot) -> io::Result<()> {
    let dir = state_path(g).parent().unwrap().to_path_buf();
    if !dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Мост ещё не создал каталог",
        ));
    }
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    fs::write(dir.join("frame-request.txt"), stamp.to_string())
}
pub fn frame_path(g: &GameRoot) -> PathBuf {
    state_path(g).with_file_name("frame.bmp")
}
pub fn frame(g: &GameRoot) -> io::Result<Frame> {
    let p = frame_path(g);
    if fs::metadata(&p)?.len() > 128 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Слишком большой кадр",
        ));
    }
    Frame::from_bmp(&fs::read(p)?)
}
#[cfg(test)]
mod frame_tests {
    use super::*;
    #[test]
    fn bad_bmp() {
        assert!(Frame::from_bmp(&[0; 54]).is_err());
    }
    #[test]
    fn tiny_bmp() {
        let mut b = vec![0u8; 58];
        b[..2].copy_from_slice(b"BM");
        b[10..14].copy_from_slice(&54u32.to_le_bytes());
        b[14..18].copy_from_slice(&40u32.to_le_bytes());
        b[18..22].copy_from_slice(&1u32.to_le_bytes());
        b[22..26].copy_from_slice(&1u32.to_le_bytes());
        b[26] = 1;
        b[28] = 24;
        let f = Frame::from_bmp(&b).unwrap();
        assert_eq!((f.width, f.height, f.pixels.len()), (1, 1, 4));
    }
}

pub fn command(g: &GameRoot, op: &str, arg: u32) -> io::Result<()> {
    if !matches!(
        op,
        "arm"
            | "disarm"
            | "spawn"
            | "day"
            | "night"
            | "stand"
            | "dance"
            | "freeze"
            | "remove"
            | "capture"
    ) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Неизвестная команда",
        ));
    }
    let path = state_path(g).with_file_name("command.txt");
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    fs::write(path, format!("VF2|{stamp}|{op}|{arg}"))
}
pub fn heartbeat(g: &GameRoot) -> io::Result<()> {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    fs::write(
        state_path(g).with_file_name("heartbeat.txt"),
        stamp.to_string(),
    )
}
pub fn native_pose(g: &GameRoot) -> PathBuf {
    state_path(g).with_file_name("native-pose.vfp")
}

/// Exact renderer samples, not a resampled animation. Keep duplicate draw passes
/// and report distinct poses so a later simulation clock can assign real times.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct NativePose {
    pub sid: u32,
    pub bones: u32,
    pub samples: u32,
    pub distinct: u32,
    pub bytes: Vec<u8>,
}
impl NativePose {
    pub fn from_bytes(bytes: Vec<u8>) -> io::Result<Self> {
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "Повреждён захват матриц Vital");
        if bytes.len() < 16 || bytes.get(..4) != Some(b"VFP1") {
            return Err(bad());
        }
        let field = |p: usize| u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap());
        let (sid, bones, samples) = (field(4), field(8), field(12));
        if sid == 0 || sid >= 8192 || bones == 0 || bones > 200 || samples == 0 || samples > 10000 {
            return Err(bad());
        }
        let bpf = bones as usize * 48;
        if bytes.len() != 16 + bpf * samples as usize {
            return Err(bad());
        }
        if bytes[16..]
            .chunks_exact(4)
            .any(|b| !f32::from_le_bytes(b.try_into().unwrap()).is_finite())
        {
            return Err(bad());
        }
        let distinct = bytes[16..]
            .chunks_exact(bpf)
            .collect::<std::collections::HashSet<_>>()
            .len() as u32;
        Ok(Self {
            sid,
            bones,
            samples,
            distinct,
            bytes,
        })
    }
}
pub fn read_native_pose(g: &GameRoot) -> io::Result<NativePose> {
    let p = native_pose(g);
    if fs::metadata(&p)?.len() > 128 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Захват слишком большой",
        ));
    }
    NativePose::from_bytes(fs::read(p)?)
}
#[cfg(test)]
mod native_pose_tests {
    use super::*;
    #[test]
    fn draw_passes_are_not_unique_poses() {
        let mut b = b"VFP1".to_vec();
        for v in [179u32, 1, 2] {
            b.extend(v.to_le_bytes())
        }
        b.extend([0; 96]);
        let p = NativePose::from_bytes(b).unwrap();
        assert_eq!((p.samples, p.bones, p.distinct), (2, 1, 1));
    }
    #[test]
    fn malformed_capture() {
        assert!(NativePose::from_bytes(b"VFP1".to_vec()).is_err());
    }
}
