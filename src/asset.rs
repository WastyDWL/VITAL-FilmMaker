use encoding_rs::WINDOWS_1251;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct GameRoot(pub PathBuf);
impl GameRoot {
    pub fn validate(p: impl AsRef<Path>) -> io::Result<Self> {
        let p = fs::canonicalize(p)?;
        let found = fs::read_dir(&p)?.filter_map(Result::ok).any(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case("xenus.exe"))
                && entry.path().is_file()
        });
        if !found {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "В выбранной папке нет XENUS.EXE",
            ));
        }
        Ok(Self(p))
    }
    pub fn detect() -> io::Result<Self> {
        let mut candidates = Vec::new();
        if let Some(p) = std::env::var_os("VITAL_FILMMAKER_GAME") {
            candidates.push(PathBuf::from(p));
        }
        if let Some(p) = std::env::var_os("LOCALAPPDATA") {
            let config = PathBuf::from(p).join("VitalFilmmaker/settings.json");
            if let Ok(bytes) = fs::read(config) {
                #[derive(Deserialize)]
                struct SavedGame {
                    game_root: PathBuf,
                }
                if let Ok(saved) = serde_json::from_slice::<SavedGame>(&bytes) {
                    candidates.push(saved.game_root);
                }
            }
        }
        if let Ok(p) = std::env::current_dir() {
            candidates.push(p);
        }
        if let Ok(p) = std::env::current_exe() {
            if let Some(parent) = p.parent() {
                candidates.push(parent.to_path_buf());
            }
        }
        for p in candidates {
            if let Ok(c) = Self::validate(p) {
                return Ok(c);
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "XENUS.EXE не найден. Укажите папку игры или VITAL_FILMMAKER_GAME.",
        ))
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum Kind {
    Cutscene,
    Cell,
    Sid,
    Model,
    Animation,
    Level,
    Skin,
    Material,
    Texture,
    Particle,
    Sound,
}
impl Kind {
    pub const ALL: [Kind; 11] = [
        Self::Cutscene,
        Self::Cell,
        Self::Sid,
        Self::Model,
        Self::Animation,
        Self::Level,
        Self::Skin,
        Self::Material,
        Self::Texture,
        Self::Particle,
        Self::Sound,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Cutscene => "Катсцены Vital",
            Self::Cell => "Клетки мира",
            Self::Sid => "SID / актёры",
            Self::Model => "Модели RF2",
            Self::Animation => "Анимации QRC",
            Self::Level => "Уровни LV2",
            Self::Skin => "Скины SKN",
            Self::Material => "Материалы",
            Self::Texture => "Текстуры",
            Self::Particle => "Эффекты",
            Self::Sound => "Звуки",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Asset {
    pub kind: Kind,
    pub key: String,
    pub name: String,
    pub relative: Option<String>,
    pub details: Vec<String>,
    pub size: u64,
    #[serde(default)]
    pub clip: Option<ClipInfo>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClipInfo {
    pub model_id: u32,
    pub clip_id: u16,
    pub first: u16,
    pub last: u16,
    pub fps: u16,
    pub class: u32,
    pub parts: u32,
    pub sound: u32,
}
impl ClipInfo {
    pub fn duration(&self) -> f32 {
        (self.first.abs_diff(self.last) as f32 + 1.) / (self.fps.max(1) as f32)
    }
}
#[derive(Debug, Default)]
pub struct Catalog {
    pub assets: Vec<Asset>,
    pub warnings: Vec<String>,
    pub scenes: Vec<crate::cutscene::SceneSpec>,
    pub cells: Vec<Cell>,
}

fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn cp(b: &[u8]) -> String {
    WINDOWS_1251.decode(b).0.into_owned()
}
fn le16(d: &[u8], p: usize) -> io::Result<u16> {
    d.get(p..p + 2)
        .map(|s| u16::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| invalid("u16 вне файла"))
}
fn le32(d: &[u8], p: usize) -> io::Result<u32> {
    d.get(p..p + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| invalid("u32 вне файла"))
}
fn f32at(d: &[u8], p: usize) -> io::Result<f32> {
    Ok(f32::from_bits(le32(d, p)?))
}
fn header(p: &Path, n: usize) -> io::Result<Vec<u8>> {
    let mut f = fs::File::open(p)?;
    let mut b = vec![0; n];
    f.read_exact(&mut b)?;
    Ok(b)
}
pub fn rf2_info(d: &[u8], len: u64) -> io::Result<Vec<String>> {
    if d.len() < 0x5a || !matches!(le16(d, 0)?, 0x4568 | 0x4569) {
        return Err(invalid("Некорректный RF2 заголовок"));
    }
    let mut offsets = vec![];
    for p in [0x06, 0x0a, 0x0e, 0x12, 0x16, 0x1a, 0x1e] {
        let v = le32(d, p)? as u64;
        if v > len {
            return Err(invalid("RF2 секция вне файла"));
        };
        offsets.push(v);
    }
    let b = (0..6)
        .map(|i| f32at(d, 0x22 + i * 4))
        .collect::<io::Result<Vec<_>>>()?;
    let frames = le16(d, 4)?;
    Ok(vec![
        format!("Версия {}.{}", d[2], d[3]),
        format!("Лента анимаций: {frames} кадров"),
        format!("Границы min ({:.1}, {:.1}, {:.1})", b[0], b[1], b[2]),
        format!("max ({:.1}, {:.1}, {:.1})", b[3], b[4], b[5]),
        format!("Скелет: 0x{:X} • меш: 0x{:X}", offsets[1], offsets[2]),
    ])
}
pub fn lv2_info(d: &[u8], len: u64) -> io::Result<Vec<String>> {
    if d.len() < 0x70 || le16(d, 0)? != 0x3256 || le32(d, 4)? != 0x70 {
        return Err(invalid("Некорректный LV2 заголовок"));
    }
    for p in (0x0c..=0x6c).step_by(4) {
        let v = le32(d, p)? as u64;
        if v > len {
            return Err(invalid("Секция LV2 вне файла"));
        }
    }
    Ok(vec![
        format!("Vital LV2, версия {}", le16(d, 2)?),
        format!("Флаги: 0x{:X}", le32(d, 8)?),
        format!(
            "Меш: 0x{:X} • сущности: 0x{:X}",
            le32(d, 0x48)?,
            le32(d, 0x24)?
        ),
        format!(
            "Материалы: 0x{:X} • лайтмапы: 0x{:X}",
            le32(d, 0x14)?,
            le32(d, 0x3c)?
        ),
    ])
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cell {
    pub smid: u16,
    pub col: u16,
    pub row: u16,
    pub tile: u16,
    pub rotation: u8,
    pub flags: u8,
    pub name: String,
    pub level: String,
    pub height: Option<u8>,
}
pub fn parse_cells(d: &[u8], ini: &str) -> io::Result<Vec<Cell>> {
    let n = le32(d, 0)? as usize;
    if n > 16384
        || 4usize
            .checked_add(n * 6)
            .filter(|x| *x <= d.len())
            .is_none()
    {
        return Err(invalid("Некорректная таблица WORLD.MAP"));
    }
    let mut names = BTreeMap::new();
    let mut levels = BTreeMap::new();
    for l in ini.lines() {
        if let Some((k, v)) = l.trim().split_once('=') {
            let k = k.trim().to_ascii_lowercase();
            if let Some(i) = k
                .strip_prefix("levname")
                .and_then(|i| i.parse::<u16>().ok())
            {
                levels.insert(i, v.trim().to_string());
            } else if let Some(i) = k.strip_prefix("name").and_then(|i| i.parse::<u16>().ok()) {
                names.insert(i, v.trim().to_string());
            }
        }
    }
    let mut cells = Vec::with_capacity(n);
    for i in 0..n {
        let p = 4 + i * 6;
        let smid = le16(d, p)?;
        let tile = le16(d, p + 2)?;
        let idx = tile
            .checked_add(1)
            .ok_or_else(|| invalid("Некорректный tile"))?;
        cells.push(Cell {
            smid,
            col: smid % 128,
            row: smid / 128,
            tile,
            rotation: d[p + 4],
            flags: d[p + 5],
            name: names.get(&idx).cloned().unwrap_or_default(),
            level: levels.get(&idx).cloned().unwrap_or_default(),
            height: None,
        });
    }
    // Документированный порядок: второй полноценный трёхбайтовый блок хвоста — уровень высоты.
    if n > 1 {
        let marker = cells[0].smid.to_le_bytes();
        let mut hits = 0;
        for p in 4 + n * 6..d.len().saturating_sub(n * 3) + 1 {
            if p + 2 > d.len() || d[p..p + 2] != marker {
                continue;
            }
            if cells
                .iter()
                .enumerate()
                .all(|(i, c)| le16(d, p + i * 3).ok() == Some(c.smid))
            {
                hits += 1;
                if hits == 2 {
                    for (i, c) in cells.iter_mut().enumerate() {
                        c.height = d.get(p + i * 3 + 2).copied()
                    }
                    break;
                }
            }
        }
    }
    Ok(cells)
}
#[derive(Clone, Debug)]
struct Sid {
    id: u32,
    name_id: u32,
    parent: i16,
    model: String,
    small: String,
    model_id: u32,
    kind: u8,
    side: u8,
}
pub(crate) fn section(d: &[u8], idx: usize) -> io::Result<Vec<(u32, usize, usize)>> {
    let o = le32(d, 0x10 + idx * 8)? as usize;
    let n = le32(d, 0x14 + idx * 8)? as usize;
    if n > 200000
        || o.checked_add(n.checked_mul(12).ok_or_else(|| invalid("QRC overflow"))?)
            .filter(|e| *e <= d.len())
            .is_none()
    {
        return Err(invalid("QRC таблица повреждена"));
    }
    (0..n)
        .map(|i| {
            let p = o + i * 12;
            let id = le32(d, p)?;
            let a = le32(d, p + 4)? as usize;
            let sz = le32(d, p + 8)? as usize;
            if a.checked_add(sz).filter(|e| *e <= d.len()).is_none() {
                return Err(invalid("QRC запись вне файла"));
            }
            Ok((id, a, sz))
        })
        .collect()
}
fn pstr(d: &[u8], p: &mut usize) -> io::Result<String> {
    let n = *d.get(*p).ok_or_else(|| invalid("QRC строка"))? as usize;
    *p += 1;
    let b = d
        .get(*p..*p + n)
        .ok_or_else(|| invalid("QRC строка за границей"))?;
    *p += n;
    Ok(cp(b))
}
fn sid_record(id: u32, d: &[u8]) -> io::Result<Sid> {
    let name_id = le32(d, 0)?;
    let tag = le32(d, 4)? as i32;
    let mut p = 8;
    let mut params = String::new();
    let mut kind = 0;
    let mut model_id = 0;
    match tag {
        0xfe | 0xfe01 | 0xfe02 => {
            params = pstr(d, &mut p)?;
            kind = *d.get(p).ok_or_else(|| invalid("kind"))?;
            model_id = le32(d, p + 5)?;
            p += 9
        }
        0xff => {
            params = pstr(d, &mut p)?;
            kind = *d.get(p).ok_or_else(|| invalid("kind"))?;
            p += 5
        }
        t if t <= 0 => params = pstr(d, &mut p)?,
        _ => {}
    }
    let small = pstr(d, &mut p)?;
    let model = pstr(d, &mut p)?;
    let side = if matches!(tag, 0xfe01 | 0xfe02) {
        *d.get(p).ok_or_else(|| invalid("side"))?
    } else {
        0
    };
    let parent = (params
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .parse::<i64>()
        .unwrap_or(0) as u32
        >> 16) as i16;
    Ok(Sid {
        id,
        name_id,
        parent,
        model,
        small,
        model_id,
        kind,
        side,
    })
}
pub fn parse_sids(d: &[u8], lang: u32) -> io::Result<Vec<Asset>> {
    if d.get(0..4) != Some(b"ZRes") {
        return Err(invalid("Не resource.qrc"));
    }
    let mut names = HashMap::new();
    for (id, o, sz) in section(d, 0)? {
        if id >> 24 == lang && sz >= 4 {
            let n = le16(d, o + 2)? as usize;
            if n <= sz - 4 {
                names.insert(id & 0xffffff, cp(&d[o + 4..o + 4 + n]));
            }
        }
    }
    let mut sids = BTreeMap::new();
    for (id, o, sz) in section(d, 4)? {
        if id > 0 && id < 0x2000 {
            if let Ok(s) = sid_record(id, &d[o..o + sz]) {
                sids.insert(id, s);
            }
        }
    }
    Ok(sids
        .values()
        .map(|s| {
            let base = if s.parent > 0 {
                sids.get(&(s.parent as u32)).unwrap_or(s)
            } else {
                s
            };
            let name = names
                .get(&(0x110000 | base.name_id))
                .or_else(|| names.get(&(base.name_id & 0xffffff)))
                .map(|x| x.replace('|', " "))
                .unwrap_or_else(|| format!("SID {}", s.id));
            Asset {
                kind: Kind::Sid,
                key: format!("sid:{}", s.id),
                name,
                relative: None,
                size: 0,
                clip: None,
                details: vec![
                    format!("SID: {} • родитель: {}", s.id, s.parent),
                    format!("RF2 / SKN: {}", base.model),
                    format!("Портрет: {}", base.small),
                    format!(
                        "Model ID: {} • тип: {} • сторона: {}",
                        base.model_id, s.kind, s.side
                    ),
                ],
            }
        })
        .collect())
}
/// Original QRC model header: part visibility is tied to the model ID, not just its RF2 path.
#[derive(Clone, Debug)]
pub struct ModelParts {
    pub id: u32,
    pub rf2: String,
    pub required: u32,
    pub random: u32,
}
pub fn parse_model_parts(d: &[u8]) -> io::Result<Vec<ModelParts>> {
    if d.get(0..4) != Some(b"ZRes") {
        return Err(invalid("Не resource.qrc"));
    }
    let mut out = Vec::new();
    for (rid, o, sz) in section(d, 11)? {
        if rid & 0xffff != 0xffff || sz < 0x211 {
            continue;
        }
        let b = &d[o..o + sz];
        let pn = b[130] as usize;
        if pn == 0 || 131 + pn > 260 {
            continue;
        }
        let rf2 = format!(
            "rf2/{}",
            cp(&b[131..131 + pn])
                .trim_end_matches('\0')
                .replace('\\', "/")
        );
        if !safe_relative(&rf2) {
            continue;
        }
        out.push(ModelParts {
            id: rid >> 16,
            rf2,
            required: le32(b, 0x208)?,
            random: le32(b, 0x20c)?,
        });
    }
    out.sort_by_key(|m| m.id);
    Ok(out)
}

/// Native QRC section 11 record (model_id << 16 | 0xFFFE) contains a table
/// of 49-byte Pascal strings, indexed by the exact original clip ID. Keep
/// semantic names in Asset metadata; ClipInfo and serialized project IDs stay
/// unchanged (no synthetic renumbering or guessed names).
const SEMANTIC_PREFIX: &str = "QRC semantic: ";
fn parse_semantic_table(data: &[u8]) -> Vec<Option<String>> {
    if data.is_empty() || data.len() % 49 != 0 || data.len() / 49 > u16::MAX as usize {
        return Vec::new();
    }
    data.chunks_exact(49)
        .map(|row| {
            let n = row[0] as usize;
            if n == 0 || n >= 49 {
                return None;
            }
            let text = cp(&row[1..=n]);
            let text = text.trim_end_matches('\0').trim();
            if text.is_empty() || text.chars().any(|c| c.is_control()) {
                None
            } else {
                Some(text.to_owned())
            }
        })
        .collect()
}
pub fn animation_semantic(asset: &Asset) -> Option<&str> {
    (asset.kind == Kind::Animation).then_some(())?;
    asset
        .details
        .iter()
        .find_map(|s| s.strip_prefix(SEMANTIC_PREFIX))
}
/// Select the original facial-only speaking animation by native semantic name,
/// never assume an arbitrary clip's numerical ID. Prefer the selected SID's
/// model variant, and use only another variant with the exact same RF2 path.
pub fn face_talk_clip(catalog: &Catalog, rf2: &str, model_id: Option<u32>) -> Option<ClipInfo> {
    let rf2 = rf2.replace('\\', "/");
    catalog
        .assets
        .iter()
        .filter(|a| {
            a.relative
                .as_deref()
                .is_some_and(|p| p.replace('\\', "/").eq_ignore_ascii_case(&rf2))
        })
        .filter(|a| {
            animation_semantic(a).is_some_and(|name| name.eq_ignore_ascii_case("FACE_MOUSETALK"))
        })
        .filter_map(|a| a.clip.as_ref())
        .filter(|clip| clip.fps > 0 && clip.first != clip.last)
        .min_by_key(|clip| (Some(clip.model_id) != model_id, clip.model_id, clip.clip_id))
        .cloned()
}
pub fn parse_animations(d: &[u8]) -> io::Result<Vec<Asset>> {
    if d.get(0..4) != Some(b"ZRes") {
        return Err(invalid("Не resource.qrc"));
    }
    let records = section(d, 11)?;
    let mut semantics = HashMap::<u32, Vec<Option<String>>>::new();
    for &(rid, o, sz) in &records {
        if rid & 0xffff == 0xfffe {
            semantics.insert(rid >> 16, parse_semantic_table(&d[o..o + sz]));
        }
    }
    let mut models = BTreeMap::<u32, (String, String, u32, u32)>::new();
    for &(rid, o, sz) in &records {
        if rid & 0xffff == 0xffff && sz >= 0x211 {
            let b = &d[o..o + sz];
            let nn = b[1] as usize;
            let pn = b[130] as usize;
            if 2 + nn <= 130 && 131 + pn <= 260 {
                models.insert(
                    rid >> 16,
                    (
                        cp(&b[2..2 + nn]),
                        cp(&b[131..131 + pn]),
                        le32(b, 0x208)?,
                        le32(b, 0x20c)?,
                    ),
                );
            }
        }
    }
    let mut assets = Vec::new();
    for (rid, o, sz) in records {
        if sz != 27 {
            continue;
        }
        let b = &d[o..o + sz];
        if le32(b, 0)? != 0xffff || le32(b, 4)? != 2 {
            continue;
        }
        let mid = rid >> 16;
        let Some((name, path, required, random)) = models.get(&mid) else {
            continue;
        };
        let clip = ClipInfo {
            model_id: mid,
            clip_id: (rid & 0xffff) as u16,
            first: le16(b, 8)?,
            last: le16(b, 10)?,
            fps: le16(b, 12)?,
            class: le32(b, 15)?,
            parts: le32(b, 19)?,
            sound: le32(b, 23)?,
        };
        let relative = format!("rf2/{}", path.replace('\\', "/"));
        let title = if name.is_empty() { path } else { name };
        let semantic = semantics
            .get(&mid)
            .and_then(|v| v.get(clip.clip_id as usize))
            .and_then(Option::as_deref);
        let mut asset = Asset {
            kind: Kind::Animation,
            key: format!("anim:{}:{}", mid, clip.clip_id),
            name: if let Some(label) = semantic {
                format!("{title} · {label} · #{}", clip.clip_id)
            } else {
                format!("{title} · #{}", clip.clip_id)
            },
            relative: safe_relative(&relative).then_some(relative),
            size: 0,
            details: vec![
                format!("Model ID: {} • клип ID: {}", mid, clip.clip_id),
                format!("Кадры {} → {} • {} FPS", clip.first, clip.last, clip.fps),
                format!("Длительность: {:.3} с", clip.duration()),
                format!("Класс 0x{:08X} • части 0x{:08X}", clip.class, clip.parts),
                format!("Req 0x{:08X} • Rnd 0x{:08X}", required, random),
                format!("Sound ID: {}", clip.sound),
            ],
            clip: Some(clip),
        };
        if let Some(label) = semantic {
            asset.details.insert(0, format!("{SEMANTIC_PREFIX}{label}"));
        }
        assets.push(asset);
    }
    Ok(assets)
}
fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}
pub fn safe_relative(p: &str) -> bool {
    !p.is_empty()
        && !p.contains(':')
        && !p.split(['/', '\\']).any(|e| e == ".." || e.is_empty())
        && !Path::new(p).is_absolute()
}
fn scan_dir(root: &Path, dir: &Path, kind: Kind, exts: &[&str], out: &mut Catalog) {
    let Ok(items) = fs::read_dir(dir) else { return };
    for item in items.flatten() {
        let Ok(ty) = item.file_type() else { continue };
        let path = item.path();
        if ty.is_symlink() {
            continue;
        }
        if ty.is_dir() {
            scan_dir(root, &path, kind, exts, out);
            continue;
        }
        if !ty.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !exts.contains(&ext.as_str()) {
            continue;
        }
        let size = item.metadata().map(|m| m.len()).unwrap_or(0);
        let relative = rel(root, &path);
        let mut details = vec![format!("Формат: .{}", ext.to_uppercase())];
        let res = match kind {
            Kind::Model => header(&path, 0x5a).and_then(|h| rf2_info(&h, size)),
            Kind::Level => header(&path, 0x70).and_then(|h| lv2_info(&h, size)),
            Kind::Skin => fs::read(&path).map(|b| {
                vec![format!(
                    "Варианты: {}",
                    cp(&b).lines().filter(|l| l.trim().starts_with('[')).count()
                )]
            }),
            _ => Ok(vec![]),
        };
        match res {
            Ok(v) => details.extend(v),
            Err(e) => {
                details.push(format!("Проверка заголовка: {e}"));
                out.warnings.push(relative.clone());
            }
        }
        out.assets.push(Asset {
            kind,
            key: relative.clone(),
            name: path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            relative: Some(relative),
            details,
            size,
            clip: None,
        });
    }
}
impl Catalog {
    pub fn load(g: &GameRoot) -> io::Result<Self> {
        let mut out = Self::default();
        for (dir, k, ext) in [
            ("rf2", Kind::Model, &["rf2"][..]),
            ("lev", Kind::Level, &["lv2"]),
            ("Skin", Kind::Skin, &["skn"]),
            ("materials", Kind::Material, &["mat"]),
            (
                "TEXTURES",
                Kind::Texture,
                &["tga", "bmp", "dds", "jpg", "png"],
            ),
            ("particles", Kind::Particle, &["ppr"]),
            ("sounds", Kind::Sound, &["wav", "ogg"]),
        ] {
            scan_dir(&g.0, &g.0.join(dir), k, ext, &mut out)
        }
        let cells = parse_cells(
            &fs::read(g.0.join("map/WORLD.MAP"))?,
            &cp(&fs::read(g.0.join("mapdata/list.ini"))?),
        )?;
        out.cells = cells.clone();
        out.assets.extend(cells.into_iter().map(|c| Asset {
            kind: Kind::Cell,
            key: format!("smid:{}", c.smid),
            name: format!(
                "{} · {}:{}",
                if c.name.is_empty() {
                    "Клетка"
                } else {
                    &c.name
                },
                c.col,
                c.row
            ),
            relative: (!c.level.is_empty()).then(|| format!("lev/{}", c.level.replace('\\', "/"))),
            size: 0,
            clip: None,
            details: vec![
                format!("SMID: {} • tile: {}", c.smid, c.tile),
                format!("Столбец {}, строка {} • 200 м", c.col, c.row),
                format!(
                    "Поворот: {}° • флаги: 0x{:02X}",
                    c.rotation as u16 * 90,
                    c.flags
                ),
                format!(
                        "Высота: {}",
                        c.height
                            .map(|v| format!("{} м", v as u32 * 73))
                            .unwrap_or("не определена".into())
                    ),
            ],
        }));
        match fs::read(g.0.join("resource.qrc")) {
            Ok(b) => {
                match parse_sids(&b, 0) {
                    Ok(v) => out.assets.extend(v),
                    Err(e) => out.warnings.push(format!("SID: {e}")),
                }
                match parse_animations(&b) {
                    Ok(v) => out.assets.extend(v),
                    Err(e) => out.warnings.push(format!("QRC animation: {e}")),
                }
            }
            Err(e) => out.warnings.push(format!("QRC: {e}")),
        }
        if let Ok(scenes) = crate::cutscene::scan(g) {
            out.assets.extend(scenes.iter().map(|s| s.asset()));
            out.scenes = scenes;
        }
        out.assets
            .sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(out)
    }
    pub fn filtered(&self, k: Kind, q: &str) -> Vec<usize> {
        let q = q.to_lowercase();
        self.assets
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                a.kind == k
                    && (q.is_empty()
                        || a.name.to_lowercase().contains(&q)
                        || a.key.to_lowercase().contains(&q)
                        || a.details.iter().any(|d| d.to_lowercase().contains(&q)))
            })
            .map(|(i, _)| i)
            .collect()
    }
    pub fn count(&self, k: Kind) -> usize {
        self.assets.iter().filter(|a| a.kind == k).count()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_qrc_semantic_slot() {
        let mut table = vec![0u8; 49 * 320];
        let name = b"FACE_MOUSETALK";
        table[195 * 49] = name.len() as u8;
        table[195 * 49 + 1..195 * 49 + 1 + name.len()].copy_from_slice(name);
        let parsed = parse_semantic_table(&table);
        assert_eq!(parsed.len(), 320);
        assert_eq!(parsed[195].as_deref(), Some("FACE_MOUSETALK"));
        assert_eq!(parsed[194], None);
        assert!(parse_semantic_table(&table[..100]).is_empty());
    }
    #[test]
    #[ignore = "requires original SDK resource.qrc"]
    fn sdk_face_clip_semantic() {
        let g = GameRoot::detect().unwrap();
        let data = fs::read(g.0.join("resource.qrc")).unwrap();
        let catalog = Catalog {
            assets: parse_animations(&data).unwrap(),
            ..Default::default()
        };
        let clip = face_talk_clip(&catalog, "rf2/actors/kir_cia.rf2", Some(124)).unwrap();
        assert_eq!(clip.model_id, 124);
        assert_eq!(clip.clip_id, 195);
        assert_eq!((clip.first, clip.last, clip.fps), (12, 38, 25));
        let girl = face_talk_clip(&catalog, "rf2/actors/kir_girl_1.rf2", Some(13)).unwrap();
        assert_eq!(
            (girl.model_id, girl.clip_id, girl.first, girl.last),
            (13, 195, 165, 218)
        );
        assert_eq!(
            face_talk_clip(&catalog, "rf2/actors/act_aztech.rf2", Some(147))
                .unwrap()
                .clip_id,
            195
        ); // semantic alone is not proof of mouth rig support
    }
    #[test]
    fn game_root_requires_only_xenus_exe_in_any_directory() {
        let folder = std::env::temp_dir().join(format!(
            "vital-game-root-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&folder).unwrap();
        let missing = GameRoot::validate(&folder).is_err();
        let exe = folder.join("XENUS.EXE");
        fs::create_dir(&exe).unwrap();
        let directory_rejected = GameRoot::validate(&folder).is_err();
        fs::remove_dir(&exe).unwrap();
        fs::write(&exe, []).unwrap();
        fs::remove_file(&exe).unwrap();
        for name in ["XENUS.EXE", "Xenus.exe", "xenus.exe"] {
            let exe = folder.join(name);
            fs::write(&exe, []).unwrap();
            assert!(
                GameRoot::validate(&folder).is_ok(),
                "{name} alone must identify a game directory"
            );
            fs::remove_file(&exe).unwrap();
        }
        let wrong = folder.join("SENUS.exe");
        fs::write(&wrong, []).unwrap();
        assert!(GameRoot::validate(&folder).is_err());
        fs::remove_file(&wrong).unwrap();
        fs::remove_dir(&folder).unwrap();
        assert!(missing && directory_rejected);
    }

    #[test]
    fn bad_header() {
        assert!(rf2_info(&[0; 2], 2).is_err());
        assert!(lv2_info(&[0; 112], 112).is_err());
    }
    #[test]
    fn tile_shift() {
        let d = [1, 0, 0, 0, 129, 0, 1, 0, 2, 7];
        let c = parse_cells(&d, "name2=Forest\nlevname2=wood.lv2").unwrap();
        assert_eq!(
            (c[0].col, c[0].row, c[0].level.as_str()),
            (1, 1, "wood.lv2")
        );
    }
    #[test]
    fn malformed_world() {
        assert!(parse_cells(&[255, 255, 255, 255], "").is_err())
    }
    #[test]
    fn safe_paths() {
        assert!(safe_relative("rf2/actors/a.RF2"));
        assert!(!safe_relative("../a"));
        assert!(!safe_relative("E:\\test"));
        assert!(!safe_relative("rf2//a"))
    }
}
