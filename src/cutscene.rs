use crate::asset::{safe_relative, Asset, GameRoot, Kind};
use encoding_rs::WINDOWS_1251;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SceneSpec {
    pub name: String,
    pub folder: String,
    pub config: String,
    pub first: u16,
    pub last: u16,
    pub fps: u32,
    pub tint: f32,
    pub rotate_light: bool,
    pub camera: Option<String>,
    pub events: Option<String>,
    pub actors: Vec<String>,
    pub sound: Option<String>,
    pub hidden: Vec<u32>,
}
impl SceneSpec {
    pub fn duration(&self) -> f32 {
        self.last.saturating_sub(self.first) as f32 / self.fps.max(1) as f32
    }
    pub fn asset(&self) -> Asset {
        Asset {
            kind: Kind::Cutscene,
            key: format!("cutscene:{}", self.name),
            name: format!("SCENE-{}", self.name),
            relative: Some(self.config.clone()),
            size: 0,
            clip: None,
            details: vec![
                format!("Кадры {} → {} • {} FPS", self.first, self.last, self.fps),
                format!(
                    "Длительность {:.2} с • {} актёров",
                    self.duration(),
                    self.actors.len()
                ),
                format!(
                    "Камера: {} • события: {}",
                    self.camera.is_some(),
                    self.events.is_some()
                ),
                format!(
                    "TintLighting {:.2} • RotateLighting {}",
                    self.tint, self.rotate_light
                ),
                format!("HidePid: {}", self.hidden.len()),
            ],
        }
    }
}
fn err(t: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, t)
}
fn ci(dir: &Path, name: &str) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}
pub fn parse_config(s: &str) -> io::Result<(u16, u16, u32, f32, bool, Vec<u32>)> {
    let k: BTreeMap<String, String> = s
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(a, b)| (a.trim().to_ascii_lowercase(), b.trim().to_owned()))
        .collect();
    let first = k
        .get("startframe")
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| err("Нет StartFrame"))?;
    let last = k
        .get("endframe")
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| err("Нет EndFrame"))?;
    let fps = k
        .get("fps")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 1. && *v <= 240.)
        .ok_or_else(|| err("Неверный FPS"))? as u32;
    if last < first {
        return Err(err("EndFrame раньше StartFrame"));
    }
    let tint = k
        .get("tintlighting")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.);
    let rotate = k
        .get("rotatelighting")
        .is_some_and(|v| v != "0" && !v.is_empty());
    let hidden = k
        .iter()
        .filter(|(k, _)| k.starts_with("hidepid"))
        .filter_map(|(_, v)| v.parse().ok())
        .collect();
    Ok((first, last, fps, tint, rotate, hidden))
}
pub fn scan(g: &GameRoot) -> io::Result<Vec<SceneSpec>> {
    let root = g.0.join("rf2/cutscenes");
    let mut out = vec![];
    for d in fs::read_dir(&root)?.flatten() {
        if !d.file_type()?.is_dir() {
            continue;
        }
        let folder = d.file_name().to_string_lossy().into_owned();
        let Some(name) = folder
            .to_ascii_uppercase()
            .strip_prefix("SCENE-")
            .map(str::to_owned)
        else {
            continue;
        };
        let dir = d.path();
        let Some(cfg) = ci(&dir, "CUTSCENE.TXT") else {
            continue;
        };
        let config = WINDOWS_1251.decode(&fs::read(&cfg)?).0.into_owned();
        let (first, last, fps, tint, rotate_light, hidden) = parse_config(&config)?;
        let rf = |p: &Path| {
            p.strip_prefix(&g.0)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        };
        let mut camera = None;
        let mut events = None;
        let mut actors = vec![];
        for e in fs::read_dir(&dir)?.flatten() {
            if !e.file_type()?.is_file() {
                continue;
            }
            let n = e.file_name().to_string_lossy().to_ascii_uppercase();
            if !n.ends_with(".RF2") {
                continue;
            }
            let p = rf(&e.path());
            if !safe_relative(&p) {
                continue;
            }
            if n == "CAMERA.RF2" {
                camera = Some(p)
            } else if n == "EVENTS.RF2" {
                events = Some(p)
            } else {
                actors.push(p)
            }
        }
        actors.sort();
        let audio = g.0.join("sounds/cutscenes");
        let sound = ci(&audio, &format!("{name}.WAV")).map(|x| rf(&x));
        out.push(SceneSpec {
            name,
            folder: rf(&dir),
            config: rf(&cfg),
            first,
            last,
            fps,
            tint,
            rotate_light,
            camera,
            events,
            actors,
            sound,
            hidden,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config() {
        let (f, l, p, t, r, h) = parse_config(
            "StartFrame=1\nEndFrame=700\nFPS=30\nTintLighting=0.8\nRotateLighting=1\nHidePid1=134",
        )
        .unwrap();
        assert_eq!((f, l, p, r, h), (1, 700, 30, true, vec![134]));
        assert!((t - 0.8).abs() < 0.001);
    }
}
