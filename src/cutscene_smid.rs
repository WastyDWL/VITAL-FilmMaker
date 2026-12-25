//! Original Xenus cutscene anchors. These values are the SMID passed to
//! TCutSceneManager::Play, not inferred from the current editor view.
use crate::{
    asset::{safe_relative, Cell, GameRoot},
    cutscene::SceneSpec,
};
use std::{fs, io, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocationEvidence {
    /// Checked installed stock game.dll call sites and WORLD.MAP.
    GameCode,
    /// Unique map cell corresponding to original DESC.TXT or its explicit SMID.
    Description,
    /// SCENE-1A is not called by the checked game executable; the stock room
    /// occurs in two isolated cells whose level, height and rotation are identical.
    EquivalentRoom,
}
impl LocationEvidence {
    pub fn label(self) -> &'static str {
        match self {
            Self::GameCode => "игровой код",
            Self::Description => "DESC.TXT",
            Self::EquivalentRoom => "DESC.TXT: эквивалентная ROOM.LV2, вызов в игре не найден",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneLocation {
    pub smid: u16,
    pub evidence: LocationEvidence,
}

// Audited raw RVA ranges in both original SDK and Steam game.dll, identical
// despite unrelated file differences. Include both call paths to scenes 7/10,
// helper forwarding EBX at RVA C4878, direct calls, dynamic scene groups, and
// the initialized scene-1B lookup table at RVA 116D40. FNV guards this specific
// verified code version; it is not an authenticity/security checksum.
const STOCK_RANGES: &[(usize, usize)] = &[
    (0x15634, 0x15767),
    (0xC2500, 0xC27A7),
    (0xC38A4, 0xC3D85),
    (0xC3FC0, 0xC4170),
    (0xC42B0, 0xC44F8),
    (0xC4780, 0xC48AC),
    (0xC48B0, 0xC4932),
    (0xC49E0, 0xC4B43),
    (0xF3B94, 0xF3E20),
    (0x116D40, 0x116D60),
];
const STOCK_FNV: u64 = 0x1590810C3D8A61F5;

// Other editions can use the description, never an unverified stock constant.
// Relevant verified call sites (image base 62000000):
// 10: 62015762 / 620C4150; 12: 620C38E4; 13-1: 620C3939;
// 13-2: 620C442F; 14-1: 620C4913; 14-2: 620C44AD;
// 1B-1: 620C4B17; 1B-2..7: 620C4357, indexed DWORD table 62116D40;
// 2A/2B: 620C3C0E; 2C: 620C3C41; 3: 620C3CCC;
// 4A: 620C4006; 4B-1: 620C265D; 4B-2: 620C43BF;
// 5: 620C399A; 6: 620C275B; 7: 62015643 / 620C4119;
// 8: 620C3A64; 9: 620C3AEF.
// Note original DESC.TXT for 1B-1/1B-6 names a different level; engine
// anchors are authoritative: square_bush and RdAtCurv respectively.
const STOCK: &[(&str, u16, &str, u8)] = &[
    ("10", 1081, "island_dona_pedro_2.lv2", 0),
    ("12", 4921, "bb/b22.lv2", 0),
    ("13-1", 4921, "bb/b22.lv2", 0),
    ("13-2", 4921, "bb/b22.lv2", 0),
    ("14-1", 4921, "bb/b22.lv2", 0),
    ("14-2", 4793, "bb/b32.lv2", 0),
    ("1B-1", 6531, "square_bush.lv2", 0),
    ("1B-2", 6534, "hob_polosa.lv2", 0),
    ("1B-3", 6535, "hob_polosa_2.lv2", 0),
    ("1B-4", 6537, "rdat_tunnel.lv2", 1),
    ("1B-5", 6538, "rdatcurv.lv2", 1),
    ("1B-6", 6538, "rdatcurv.lv2", 1),
    (
        "1B-7",
        3850,
        "cty_puerto_sombra/cty_puerto_sombra_p1.lv2",
        0,
    ),
    ("2A", 4378, "villa/drugvilla01.lv2", 2),
    ("2B", 4378, "villa/drugvilla01.lv2", 2),
    ("2C", 4378, "villa/drugvilla01.lv2", 2),
    ("3", 3722, "cty_puerto_sombra/cty_puerto_sombra_p2.lv2", 0),
    ("4A", 4021, "lonelyhouse01.lv2", 0),
    ("4B-1", 4021, "lonelyhouse01.lv2", 0),
    ("4B-2", 1304, "lonelyhouse02.lv2", 1),
    ("5", 2704, "sl_plant2_n.lv2", 1),
    ("6", 3879, "hob_indian_vilage4.lv2", 2),
    ("7", 4518, "ruins/hostpot03.lv2", 0),
    ("8", 4378, "villa/drugvilla01.lv2", 2),
    ("9", 1081, "island_dona_pedro_2.lv2", 0),
];

fn u16at(b: &[u8], p: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(p..p.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn u32at(b: &[u8], p: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(p..p.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn checked_code_fingerprint(b: &[u8]) -> Option<u64> {
    if !b.starts_with(b"MZ") {
        return None;
    }
    let pe = u32at(b, 0x3c)? as usize;
    if b.get(pe..pe.checked_add(4)?)? != b"PE\0\0" || u16at(b, pe.checked_add(4)?)? != 0x14c {
        return None;
    }
    let sections = u16at(b, pe.checked_add(6)?)? as usize;
    if !(1..=64).contains(&sections) {
        return None;
    }
    let opt_size = u16at(b, pe.checked_add(20)?)? as usize;
    let opt = pe.checked_add(24)?;
    if opt_size < 32 || u16at(b, opt)? != 0x10b || u32at(b, opt.checked_add(28)?)? != 0x62000000 {
        return None;
    }
    let table = opt.checked_add(opt_size)?;
    let mut hash = 0xcbf29ce484222325u64;
    for &(lo, hi) in STOCK_RANGES {
        let mut bytes = None;
        for i in 0..sections {
            let at = table.checked_add(i.checked_mul(40)?)?;
            let va = u32at(b, at.checked_add(12)?)? as usize;
            let len = u32at(b, at.checked_add(16)?)? as usize;
            let raw = u32at(b, at.checked_add(20)?)? as usize;
            if lo >= va && hi <= va.checked_add(len)? {
                bytes = b.get(raw.checked_add(lo - va)?..raw.checked_add(hi - va)?);
                break;
            }
        }
        for &v in bytes? {
            hash = (hash ^ u64::from(v)).wrapping_mul(0x100000001b3);
        }
    }
    Some(hash)
}

fn normalize_scene(name: &str) -> String {
    let n = name.trim().to_ascii_uppercase();
    n.strip_prefix("SCENE-").unwrap_or(&n).to_owned()
}
fn normpath(p: &str) -> String {
    p.trim().replace('\\', "/").to_ascii_lowercase()
}
fn stock_entry(name: &str) -> Option<(u16, &'static str, u8)> {
    let n = normalize_scene(name);
    STOCK
        .iter()
        .find(|&(key, _, _, _)| *key == n)
        .map(|&(_, smid, level, rot)| (smid, level, rot))
}
/// Informational only: inspect installed DLL + cells with SceneLocator before applying.
pub fn stock_smid(scene_name: &str) -> Option<u16> {
    stock_entry(scene_name).map(|x| x.0)
}
fn invalid(s: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s.into())
}

// Files contain cp1251/cp866 commentary, but every native LV2 path or exported
// SMID is ASCII. Only accept whole path tokens on line(s), not substrings.
fn description(data: &[u8]) -> (Vec<String>, Vec<u16>) {
    let text = String::from_utf8_lossy(data);
    let mut paths = Vec::new();
    let mut smids = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let lower = line.to_ascii_lowercase();
        if let Some(value) = lower
            .strip_prefix("smid ")
            .or_else(|| lower.strip_prefix("smid="))
        {
            if let Ok(n) = value.trim().parse::<u16>() {
                if !smids.contains(&n) {
                    smids.push(n);
                }
            }
        }
        for t in lower.split(|c: char| {
            !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '\\'))
        }) {
            if t.ends_with(".lv2") && safe_relative(t) {
                let t = normpath(t);
                if !paths.contains(&t) {
                    paths.push(t);
                }
            }
        }
    }
    (paths, smids)
}
fn level_matches(cell: &Cell, names: &[String]) -> bool {
    let path = normpath(&cell.level);
    names
        .iter()
        .any(|n| path == *n || path.strip_suffix(n).is_some_and(|s| s.ends_with('/')))
}
fn isolated(c: &Cell, cells: &[Cell]) -> bool {
    !cells
        .iter()
        .any(|o| o.smid != c.smid && o.col.abs_diff(c.col) <= 1 && o.row.abs_diff(c.row) <= 1)
}

pub struct SceneLocator {
    root: PathBuf,
    verified_stock_code: bool,
}
impl SceneLocator {
    pub fn new(game: &GameRoot) -> Self {
        let path = game.0.join("game.dll");
        let verified_stock_code = fs::metadata(&path)
            .ok()
            .filter(|m| m.is_file() && m.len() <= 16 * 1024 * 1024)
            .and_then(|_| fs::read(path).ok())
            .and_then(|b| checked_code_fingerprint(&b))
            == Some(STOCK_FNV);
        Self {
            root: game.0.clone(),
            verified_stock_code,
        }
    }
    pub fn locate(&self, scene: &SceneSpec, cells: &[Cell]) -> io::Result<SceneLocation> {
        self.locate_parts(&scene.name, &scene.folder, cells)
    }
    fn locate_parts(&self, name: &str, folder: &str, cells: &[Cell]) -> io::Result<SceneLocation> {
        if self.verified_stock_code {
            if let Some((smid, level, rotation)) = stock_entry(name) {
                if let Some(c) = cells.iter().find(|c| c.smid == smid) {
                    if normpath(&c.level) == level && c.rotation % 4 == rotation {
                        return Ok(SceneLocation {
                            smid,
                            evidence: LocationEvidence::GameCode,
                        });
                    }
                    // Installed map differs; do not silently assign a different
                    // position when runtime would use this numeric SMID.
                    return Err(invalid(format!("SCENE-{name}: игровой SMID {smid} соответствует {level}, но в установленном WORLD.MAP находится {}. Импорт остановлен.", c.level)));
                }
                return Err(invalid(format!(
                    "SCENE-{name}: игровой SMID {smid} отсутствует в WORLD.MAP."
                )));
            }
        }
        if !safe_relative(folder) {
            return Err(invalid("Некорректная папка кат-сцены."));
        }
        let dir = self.root.join(folder);
        let desc = fs::read_dir(dir)
            .ok()
            .and_then(|entries| {
                entries.flatten().find(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("DESC.TXT")
                })
            })
            .filter(|e| {
                e.metadata()
                    .ok()
                    .is_some_and(|m| m.is_file() && m.len() <= 1024 * 1024)
            })
            .and_then(|e| fs::read(e.path()).ok())
            .ok_or_else(|| {
                invalid(format!(
                    "SCENE-{name}: в игровом коде нет проверенного SMID, DESC.TXT отсутствует."
                ))
            })?;
        let (paths, smids) = description(&desc);
        if !smids.is_empty() {
            if smids.len() == 1
                && cells
                    .iter()
                    .any(|c| c.smid == smids[0] && (paths.is_empty() || level_matches(c, &paths)))
            {
                return Ok(SceneLocation {
                    smid: smids[0],
                    evidence: LocationEvidence::Description,
                });
            }
            return Err(invalid(format!(
                "SCENE-{name}: неоднозначный либо отсутствующий SMID из DESC.TXT."
            )));
        }
        let found: Vec<_> = cells.iter().filter(|c| level_matches(c, &paths)).collect();
        if found.len() == 1 {
            return Ok(SceneLocation {
                smid: found[0].smid,
                evidence: LocationEvidence::Description,
            });
        }
        // No actual 1A playback call is present in the stock game.dll. Both
        // ROOM cells use the same LV2 tile, orientation, height and no adjacent
        // map cells; pick the one in the intro staging row (51), not arbitrary
        // current view. With any different map, ambiguity is explicitly rejected.
        if self.verified_stock_code
            && normalize_scene(name) == "1A"
            && paths == ["room.lv2"]
            && found.len() == 2
        {
            let a = found.iter().find(|c| c.smid == 6529);
            let b = found.iter().find(|c| c.smid == 7041);
            if let (Some(a), Some(b)) = (a, b) {
                if a.tile == b.tile
                    && a.rotation == b.rotation
                    && a.height.is_some()
                    && a.height == b.height
                    && a.flags == b.flags
                    && isolated(a, cells)
                    && isolated(b, cells)
                {
                    return Ok(SceneLocation {
                        smid: a.smid,
                        evidence: LocationEvidence::EquivalentRoom,
                    });
                }
            }
        }
        let candidates = found
            .iter()
            .take(12)
            .map(|c| c.smid.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        Err(invalid(if found.is_empty() {
            format!("SCENE-{name}: нет проверенной игровой привязки и подходящей клетки DESC.TXT.")
        } else {
            format!("SCENE-{name}: DESC.TXT подходит к нескольким клеткам ({candidates}); точный SMID не установлен.")
        }))
    }
}
pub fn resolve(game: &GameRoot, scene: &SceneSpec, cells: &[Cell]) -> io::Result<SceneLocation> {
    SceneLocator::new(game).locate(scene, cells)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stock_anchors_cover_runtime_scene_set() {
        assert_eq!(STOCK.len(), 25);
        assert_eq!(
            STOCK
                .iter()
                .map(|r| r.0)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            25
        );
        assert_eq!(stock_smid("SCENE-10"), Some(1081));
        assert_eq!(stock_smid("scene-1b-1"), Some(6531));
        assert_eq!(stock_smid("1B-6"), Some(6538));
        assert_eq!(stock_smid("4B-2"), Some(1304));
        assert_eq!(stock_smid("14-2"), Some(4793));
        assert_eq!(stock_smid("1A"), None);
        assert_eq!(stock_smid("CUSTOM"), None);
        assert_eq!(checked_code_fingerprint(b"MZ"), None);
    }
    #[test]
    fn description_only_uses_exact_level_tokens_and_explicit_smid() {
        let (p, s) = description(
            b"Original cutscene\r\nroom.LV2\r\nSMID 6529\r\nSMID=6529\r\n../bad.lv2\r\n",
        );
        assert_eq!(p, vec!["room.lv2"]);
        assert_eq!(s, vec![6529]);
    }
    fn cell(smid: u16, level: &str, tile: u16, rotation: u8) -> Cell {
        Cell {
            smid,
            col: smid % 128,
            row: smid / 128,
            tile,
            rotation,
            flags: 0,
            name: String::new(),
            level: level.into(),
            height: Some(0),
        }
    }
    #[test]
    fn runtime_anchor_not_current_selected_view_and_inconsistent_map_rejected() {
        let locator = SceneLocator {
            root: PathBuf::new(),
            verified_stock_code: true,
        };
        let cells = [
            cell(3594, "city.lv2", 1, 0),
            cell(1081, "ISLAND_DONA_PEDRO_2.LV2", 3, 0),
        ];
        let r = locator.locate_parts("10", "unused", &cells).unwrap();
        assert_eq!(
            r,
            SceneLocation {
                smid: 1081,
                evidence: LocationEvidence::GameCode
            }
        );
        assert!(locator
            .locate_parts("10", "unused", &[cell(1081, "wrong.lv2", 3, 0)])
            .is_err());
    }
    #[test]
    #[ignore = "requires original SDK or Steam game assets"]
    fn installed_original_scenes_have_anchors() {
        use crate::asset::{Catalog, GameRoot};
        let game = GameRoot::detect().unwrap();
        let catalog = Catalog::load(&game).unwrap();
        let locator = SceneLocator::new(&game);
        assert!(locator.verified_stock_code);
        let mut count = 0;
        for spec in &catalog.scenes {
            let name = normalize_scene(&spec.name);
            if stock_smid(&name).is_none() && name != "1A" {
                continue;
            }
            let location = locator.locate(spec, &catalog.cells).unwrap();
            assert!(catalog.cells.iter().any(|c| c.smid == location.smid));
            if name == "1A" {
                assert_eq!(location.evidence, LocationEvidence::EquivalentRoom);
            } else {
                assert_eq!(location.evidence, LocationEvidence::GameCode);
            }
            count += 1;
        }
        assert_eq!(count, 26);
    }
}
