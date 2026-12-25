//! Installed game shadow definitions (SDK RF2/Shadow.txt and GAME.INI).
//! The SDK verender2.pdb names TShadowManager::GetShadowDescId, GetShadowPriority,
//! AddShadow, RenderShadows; DX8RENDER's SHADOWIMAGE (PSH 271) uses a projected
//! alpha silhouette. Only explicitly authored RF2 casters are eligible here.
//! lighting.ini values are exposed as *bake* settings, not live shadow strength.
use crate::asset::GameRoot;
use std::{collections::BTreeMap, fs, io, path::Path};

pub const SILHOUETTE_SIZE: u32 = 128;
pub const SILHOUETTE_FILTER: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowDescription {
    /// Complex projected quad size, metres.
    pub complex_quad_size: f32,
    /// Model-relative x/y/z offset, metres.
    pub offset: [f32; 3],
    /// Simple silhouette x/z size, metres.
    pub simple_size: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameShadowSettings {
    pub disabled: bool,
    /// Native [Game] setting (not the editor's visual preview switch).
    pub dynamic_shadows: f32,
    /// Native MAXDYNAMICSHADOWSCOUNT; 1 in the SDK GAME.INI.
    pub max_dynamic_count: usize,
}
impl Default for GameShadowSettings {
    fn default() -> Self {
        Self {
            disabled: false,
            dynamic_shadows: 1.,
            max_dynamic_count: 1,
        }
    }
}
impl GameShadowSettings {
    pub fn enabled(self) -> bool {
        !self.disabled && self.dynamic_shadows > 0. && self.max_dynamic_count > 0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BakeShadowSettings {
    pub ambient_shadow_power: Option<f32>,
    pub direct_shadow_power: Option<f32>,
    pub ls_shadow_opacity: Option<f32>,
    pub shadow_preservation: Option<f32>,
    /// Original offline light compiler sun position, centimetres.
    pub sun_position_cm: [Option<f32>; 3],
}

#[derive(Clone, Debug, Default)]
pub struct NativeShadowConfig {
    pub definitions: BTreeMap<String, ShadowDescription>,
    pub game: GameShadowSettings,
    pub bake_day: BakeShadowSettings,
    pub bake_night: BakeShadowSettings,
}

/// Canonicalise original relative RF2 keys without touching the model file.
/// Both catalog paths (rf2/actors/foo.rf2) and SDK names (ACTORS\\FOO.RF2) work.
fn model_key(raw: &str) -> Option<String> {
    let key = raw.trim().replace('\\', "/").to_ascii_lowercase();
    let key = key.strip_prefix("rf2/").unwrap_or(&key);
    if key.is_empty()
        || key.contains(':')
        || !key.ends_with(".rf2")
        || key
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return None;
    }
    Some(key.to_owned())
}

fn text_without_comment(line: &str) -> &str {
    line.split([';', '#']).next().unwrap_or("").trim()
}

fn definitions(text: &str) -> BTreeMap<String, ShadowDescription> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let Some((name, value)) = text_without_comment(line).split_once('=') else {
            continue;
        };
        let Some(key) = model_key(name) else { continue };
        // SDK declares six short integer values. Negative offsets are intentional.
        let Ok(raw) = value
            .split_whitespace()
            .map(str::parse::<i16>)
            .collect::<Result<Vec<_>, _>>()
        else {
            continue;
        };
        let Ok([complex, x, y, z, sx, sz]) = <[i16; 6]>::try_from(raw) else {
            continue;
        };
        if complex <= 0 || sx <= 0 || sz <= 0 {
            continue;
        }
        let m = |cm: i16| f32::from(cm) / 100.;
        out.insert(
            key,
            ShadowDescription {
                complex_quad_size: m(complex),
                offset: [m(x), m(y), m(z)],
                simple_size: [m(sx), m(sz)],
            },
        );
    }
    out
}

fn settings_in_section(text: &str, wanted: &str) -> BTreeMap<String, f32> {
    let mut fields = BTreeMap::new();
    let mut active = false;
    for raw in text.lines() {
        let line = text_without_comment(raw);
        if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            active = section.trim().eq_ignore_ascii_case(wanted);
            continue;
        }
        if !active {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if let Ok(v) = value.trim().parse::<f32>() {
            if v.is_finite() {
                fields.insert(key.trim().to_ascii_lowercase(), v);
            }
        }
    }
    fields
}

fn game_settings(text: &str) -> GameShadowSettings {
    let settings = settings_in_section(text, "game");
    let mut result = GameShadowSettings::default();
    if let Some(&v) = settings.get("disabledynamicshadows") {
        result.disabled = v != 0.;
    }
    if let Some(&v) = settings.get("dynamicshadows") {
        result.dynamic_shadows = v.max(0.);
    }
    if let Some(&v) = settings.get("maxdynamicshadowscount") {
        // Values are stored as float in GAME.INI, but count is integral.
        result.max_dynamic_count = v.max(0.).trunc() as usize;
    }
    result
}

fn bake_settings(text: &str, section: &str) -> BakeShadowSettings {
    let settings = settings_in_section(text, section);
    let value = |key| settings.get(key).copied();
    BakeShadowSettings {
        ambient_shadow_power: value("ambient_shadow_power"),
        direct_shadow_power: value("direct_shadowpower"),
        ls_shadow_opacity: value("lsshadowopacity"),
        shadow_preservation: value("shadowpreservation"),
        sun_position_cm: [value("sunpos_x"), value("sunpos_y"), value("sunpos_z")],
    }
}

/// Locate a single expected file/directory, without following arbitrary input paths.
fn case_insensitive_child(dir: &Path, expected: &str) -> io::Result<std::path::PathBuf> {
    if let Ok(meta) = fs::symlink_metadata(dir.join(expected)) {
        if !meta.file_type().is_symlink() {
            return Ok(dir.join(expected));
        }
    }
    fs::read_dir(dir)?
        .filter_map(Result::ok)
        .find_map(|e| {
            let matches = e
                .file_name()
                .to_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(expected));
            (matches && e.file_type().ok().is_some_and(|t| !t.is_symlink())).then(|| e.path())
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("Native shadow file {expected} missing"),
            )
        })
}
fn read_optional(root: &Path, components: &[&str]) -> io::Result<String> {
    let mut p = root.to_path_buf();
    for component in components {
        p = match case_insensitive_child(&p, component) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
            Err(e) => return Err(e),
        };
    }
    let bytes = fs::read(p)?;
    // Native files are ASCII-compatible (some comments use CP1251).
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
impl NativeShadowConfig {
    pub fn parse(shadow_txt: &str, game_ini: &str, lighting_ini: &str) -> Self {
        Self {
            definitions: definitions(shadow_txt),
            game: game_settings(game_ini),
            bake_day: bake_settings(lighting_ini, "default"),
            bake_night: bake_settings(lighting_ini, "night"),
        }
    }
    pub fn load(game: &GameRoot) -> io::Result<Self> {
        Ok(Self::parse(
            &read_optional(&game.0, &["RF2", "Shadow.txt"])?,
            &read_optional(&game.0, &["GAME.INI"])?,
            &read_optional(&game.0, &["lighting.ini"])?,
        ))
    }
    pub fn description(&self, model: &str) -> Option<&ShadowDescription> {
        self.definitions.get(&model_key(model)?)
    }
    /// Eligibility only; callers still choose priority and respect the native count.
    pub fn is_caster(&self, model: &str) -> bool {
        self.game.enabled() && self.description(model).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_paths_and_centimetres() {
        let cfg = NativeShadowConfig::parse("; comment\nvehicles\\gul_excavator.rf2=1300 0 -235 0 1 1\nactors\\kir_hero.RF2=500 0 5 0 180 180\n", "", "");
        assert_eq!(cfg.definitions.len(), 2);
        assert_eq!(
            cfg.description("RF2/VEHICLES/GUL_EXCAVATOR.RF2"),
            Some(&ShadowDescription {
                complex_quad_size: 13.,
                offset: [0., -2.35, 0.],
                simple_size: [0.01, 0.01],
            })
        );
        assert!(cfg.is_caster("Actors/Kir_Hero.rf2"));
        assert!(!cfg.is_caster("Rf2/Nature/Kir_Tree.rf2"));
    }
    #[test]
    fn game_section_and_bake_sections() {
        let cfg = NativeShadowConfig::parse("animal/kir_dog.rf2=350 0 3 -20 70 150", "[Game]\nDynamicShadows=1.000000\nMaxDynamicShadowsCount=2.000000\nDisableDynamicShadows=0\n[Boiling Point]\nDisableDynamicShadows=1\nMAXDYNAMICSHADOWSCOUNT=0", "[default]\nAmbient_Shadow_Power=.7\nDirect_ShadowPower=1\nLsShadowOpacity=.3\nShadowPreservation=2\nSunpos_X=-6969\n[night]\nLSShadowOpacity=.1");
        assert_eq!(cfg.game.max_dynamic_count, 2);
        assert!(cfg.is_caster("RF2/animal/kir_dog.rf2"));
        assert_eq!(cfg.bake_day.ambient_shadow_power, Some(0.7));
        assert_eq!(cfg.bake_day.direct_shadow_power, Some(1.));
        assert_eq!(cfg.bake_day.ls_shadow_opacity, Some(0.3));
        assert_eq!(cfg.bake_day.shadow_preservation, Some(2.));
        assert_eq!(cfg.bake_day.sun_position_cm[0], Some(-6969.));
        assert_eq!(cfg.bake_night.ls_shadow_opacity, Some(0.1));
    }
    #[test]
    fn definitions_reject_malformed_or_escaping_paths() {
        let cfg = NativeShadowConfig::parse("../a.rf2=1 0 0 0 1 1\nC:/a.rf2=1 0 0 0 1 1\n/a.rf2=1 0 0 0 1 1\na.rf2=32768 0 0 0 1 1\nb.rf2=1 0 0 0 1\nc.rf2=0 0 0 0 1 1\nd.rf2=1 0 0 0 -1 1\ne.rf2=1 0 0 0 1 1 ; valid", "[GAME]\nDISABLEDYNAMICSHADOWS=1", "");
        assert_eq!(cfg.definitions.len(), 1);
        assert!(cfg.description("e.rf2").is_some());
        assert!(!cfg.is_caster("e.rf2"));
    }
}
