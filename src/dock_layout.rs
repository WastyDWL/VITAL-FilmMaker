//! Workspace panel dimensions are preferences, never scene/project data.
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockPreferences {
    pub left: Option<i32>,
    pub right: Option<i32>,
    pub timeline: Option<i32>,
    pub classic_toolbar: bool,
    pub preview_aspect: PreviewAspect,
    pub subtitle_scale: Option<u16>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreviewAspect {
    #[default]
    Auto, Monitor, Fill, FourThree, FiveFour, SixteenNine, SixteenTen, TwentyOneNine, ThirtyTwoNine,
}
impl PreviewAspect {
    pub fn ratio(self, native: bool, monitor: Option<(i32,i32)>) -> Option<(i32,i32)> {
        match self {
            Self::Auto => Some(if native {(4,3)} else {(16,9)}),
            Self::Monitor => monitor,
            Self::Fill => None,
            Self::FourThree => Some((4,3)),
            Self::FiveFour => Some((5,4)),
            Self::SixteenNine => Some((16,9)),
            Self::SixteenTen => Some((16,10)),
            Self::TwentyOneNine => Some((21,9)),
            Self::ThirtyTwoNine => Some((32,9)),
        }
    }
    pub fn label(self) -> &'static str { match self {
        Self::Auto=>"Авто",Self::Monitor=>"По монитору",Self::Fill=>"Вся панель",Self::FourThree=>"4:3",Self::FiveFour=>"5:4",Self::SixteenNine=>"16:9",Self::SixteenTen=>"16:10",Self::TwentyOneNine=>"21:9",Self::ThirtyTwoNine=>"32:9",
    }}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockDimensions {
    pub left: i32,
    pub right: i32,
    pub timeline: i32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Divider {
    Left,
    Right,
    Bottom,
}
const LEFT_MIN: i32 = 165;
const RIGHT_MIN: i32 = 180;
const VIEW_MIN: i32 = 270;
const TIMELINE_MIN: i32 = 180;
impl DockPreferences {
    fn path() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("VitalFilmmaker").join("ui-layout.json"))
    }
    pub fn load() -> Self {
        Self::path()
            .and_then(|p| Self::read(&p).ok())
            .unwrap_or_default()
    }
    fn read(path: &Path) -> io::Result<Self> {
        if fs::metadata(path)?.len() > 4096 {
            return Err(io::Error::other("Invalid workspace layout"));
        }
        serde_json::from_slice(&fs::read(path)?).map_err(io::Error::other)
    }
    fn write(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(
            &tmp,
            serde_json::to_vec_pretty(self).map_err(io::Error::other)?,
        )?;
        fs::rename(tmp, path)
    }
    pub fn save(&self) -> io::Result<()> {
        if let Some(path) = Self::path() {
            self.write(&path)?;
        }
        Ok(())
    }
    pub fn resolve(self, w: i32, h: i32, large: bool) -> DockDimensions {
        // Preserve the original default at customary window sizes. For a smaller
        // display, shrink the preferred side panels proportionally, never the scene
        // below VIEW_MIN at supported minimum window dimensions.
        let budget = (w - 24 - VIEW_MIN).max(LEFT_MIN + RIGHT_MIN);
        let mut left = self
            .left
            .unwrap_or((w / 5).clamp(210, 280))
            .clamp(LEFT_MIN, (budget - RIGHT_MIN).max(LEFT_MIN));
        let mut right = self
            .right
            .unwrap_or((w / 5).clamp(205, 272))
            .clamp(RIGHT_MIN, (budget - LEFT_MIN).max(RIGHT_MIN));
        let sum = left + right;
        if sum > budget {
            let room = budget - LEFT_MIN - RIGHT_MIN;
            let extras = (left - LEFT_MIN) + (right - RIGHT_MIN);
            let extra_left = if extras > 0 {
                ((left - LEFT_MIN) as i64 * room as i64 / extras as i64) as i32
            } else {
                0
            };
            left = LEFT_MIN + extra_left;
            right = RIGHT_MIN + room - extra_left;
        }
        let max_t = (h - 335).max(TIMELINE_MIN);
        let normal = self
            .timeline
            .unwrap_or((h / 3).clamp(210, 285))
            .clamp(TIMELINE_MIN, max_t);
        let timeline = if large {
            (h / 2).max(normal).clamp(TIMELINE_MIN, max_t)
        } else {
            normal
        };
        DockDimensions {
            left,
            right,
            timeline,
        }
    }
    pub fn with_drag(
        mut self,
        dim: DockDimensions,
        divider: Divider,
        delta: i32,
        w: i32,
        h: i32,
    ) -> Self {
        match divider {
            Divider::Left => {
                self.left = Some(
                    (dim.left + delta)
                        .clamp(LEFT_MIN, (w - 24 - VIEW_MIN - dim.right).max(LEFT_MIN)),
                )
            }
            Divider::Right => {
                self.right = Some(
                    (dim.right - delta)
                        .clamp(RIGHT_MIN, (w - 24 - VIEW_MIN - dim.left).max(RIGHT_MIN)),
                )
            }
            Divider::Bottom => {
                self.timeline =
                    Some((dim.timeline - delta).clamp(TIMELINE_MIN, (h - 335).max(TIMELINE_MIN)))
            }
        }
        self
    }
    pub fn reset(&mut self, divider: Divider) {
        match divider {
            Divider::Left => self.left = None,
            Divider::Right => self.right = None,
            Divider::Bottom => self.timeline = None,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_unchanged_and_independent_drag() {
        let base = DockPreferences::default();
        let d = base.resolve(1597, 830, false);
        assert_eq!(
            d,
            DockDimensions {
                left: 280,
                right: 272,
                timeline: 276
            }
        );
        let p = base.with_drag(d, Divider::Left, 90, 1597, 830);
        let a = p.resolve(1597, 830, false);
        assert_eq!(a.left, 370);
        assert_eq!(a.right, d.right);
        assert_eq!(a.timeline, d.timeline);
        let q = p.with_drag(a, Divider::Right, 65, 1597, 830);
        let b = q.resolve(1597, 830, false);
        assert_eq!(b.right, 207);
        assert_eq!(b.left, a.left);
        let z = q
            .with_drag(b, Divider::Bottom, 60, 1597, 830)
            .resolve(1597, 830, false);
        assert_eq!(z.timeline, 216);
        assert_eq!(z.left, b.left);
        assert_eq!(z.right, b.right);
    }
    #[test]
    fn narrow_monitor_and_corrupt_preferences_remain_usable() {
        let p = DockPreferences {
            left: Some(i32::MAX),
            right: Some(i32::MAX),
            timeline: Some(i32::MAX),
            ..Default::default()
        };
        let d = p.resolve(1010, 635, false);
        assert!(d.left >= LEFT_MIN && d.right >= RIGHT_MIN);
        assert!(1010 - 24 - d.left - d.right >= VIEW_MIN);
        assert!(635 - d.timeline - 173 >= 162);
        let a = DockPreferences {
            left: Some(-1000),
            right: Some(-50),
            timeline: Some(-123),
            ..Default::default()
        }
        .resolve(1010, 635, false);
        assert_eq!(
            (a.left, a.right, a.timeline),
            (LEFT_MIN, RIGHT_MIN, TIMELINE_MIN)
        );
    }
    #[test]
    fn existing_panel_preferences_default_to_compact_toolbar() {
        let old: DockPreferences =
            serde_json::from_str(r#"{"left":220,"right":210,"timeline":230}"#).unwrap();
        assert!(!old.classic_toolbar);
        assert_eq!(
            (old.left, old.right, old.timeline),
            (Some(220), Some(210), Some(230))
        );
    }
    #[test]
    fn layout_roundtrip_without_touching_project_or_game_settings() {
        let dir = std::env::temp_dir().join(format!(
            "vital-layout-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("ui-layout.json");
        let p = DockPreferences {
            left: Some(230),
            right: Some(288),
            timeline: Some(205),
            classic_toolbar: true,
            preview_aspect: PreviewAspect::TwentyOneNine,
            subtitle_scale: Some(80),
        };
        p.write(&path).unwrap();
        assert_eq!(DockPreferences::read(&path).unwrap(), p);
        let mut q = p;
        q.reset(Divider::Right);
        q.write(&path).unwrap();
        assert_eq!(DockPreferences::read(&path).unwrap(), q);
    }
}
