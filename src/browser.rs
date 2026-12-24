use crate::{
    asset::{Asset, Catalog, Kind},
    model,
};
use std::collections::{BTreeMap, HashMap, HashSet};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Locations,
    Actors,
    Weapons,
    Transport,
    Props,
    Animation,
    Sounds,
    Voices,
    Effects,
    Scenes,
    Advanced,
}
impl Category {
    pub const ALL: [Self; 11] = [
        Self::Locations,
        Self::Actors,
        Self::Weapons,
        Self::Transport,
        Self::Props,
        Self::Animation,
        Self::Sounds,
        Self::Voices,
        Self::Effects,
        Self::Scenes,
        Self::Advanced,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Locations => "Локации / мир",
            Self::Actors => "Актёры",
            Self::Weapons => "Оружие",
            Self::Transport => "Транспорт",
            Self::Props => "Декорации и предметы",
            Self::Animation => "Анимации актёра",
            Self::Sounds => "Звуки",
            Self::Voices => "Голоса и диалоги",
            Self::Effects => "Спецэффекты",
            Self::Scenes => "Кат-сцены",
            Self::Advanced => "Дополнительно",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Entry {
    pub asset: usize,
    pub category: Category,
    pub group: String,
    pub label: String,
}
#[derive(Default, Debug)]
pub struct Index {
    pub entries: Vec<Entry>,
}
fn norm(p: &str) -> String {
    p.replace('\\', "/").to_lowercase()
}
fn folder(p: &str) -> String {
    p.split('/').nth(1).unwrap_or("").to_string()
}
fn map_group(p: &str) -> String {
    let parts: Vec<_> = p.split('/').collect();
    if parts.len() < 3 {
        return "Ландшафт / дороги".into();
    }
    match parts[1] {
        "cty_puerto_sombra" => "Пуэрто-Сомбра".into(),
        "cty_pueblo_faro" => "Пуэбло-Фаро".into(),
        "inventor_house" => "Дом изобретателя".into(),
        "villa" => "Виллы".into(),
        "ruins" => "Руины".into(),
        "bb" => "Базы".into(),
        "ctf" => "Территории".into(),
        v => v.to_owned(),
    }
}
fn model_group(p: &str) -> (Category, String) {
    let dir = folder(p);
    let stem = p.rsplit('/').next().unwrap_or("");
    if p.contains("/_backup") || p.contains("/-backup") {
        return (Category::Advanced, "Резервные модели".into());
    }
    if dir == "inventory"
        && (stem.contains("bullet") || stem.contains("deagle") || stem.contains("ammo"))
    {
        return (Category::Weapons, "Боеприпасы и реквизит".into());
    }
    let name = match dir.as_str() {
        "actors" | "characters" => return (Category::Actors, "Персонажи".into()),
        "animal" | "animals" => return (Category::Actors, "Животные".into()),
        "weapons" | "weapon" => {
            return (
                Category::Weapons,
                if p.contains("/low/") {
                    "Упрощённые модели"
                } else {
                    "Игровые модели"
                }
                .into(),
            )
        }
        "vehicles" | "vehicle" | "transport" | "cars" | "boats" | "aircraft" => {
            let group = if stem.contains("damaged") {
                "Повреждённые варианты"
            } else if stem.starts_with("w_")
                || stem.contains("inside")
                || stem.contains("door_fallen")
                || stem.contains("tower")
                || stem.contains("_lod")
            {
                "Кабины и детали"
            } else if ["cessna", "bell47", "ch146", "cobra", "mi8", "camolet"]
                .iter()
                .any(|x| stem.contains(x))
            {
                "Авиация"
            } else if ["boat", "podlodka", "kater", "batiskaf", "vessel"]
                .iter()
                .any(|x| stem.contains(x))
            {
                "Водный транспорт"
            } else {
                "Наземный транспорт"
            };
            return (Category::Transport, group.into());
        }
        "special" | "test" | "impostor" | "bp_mods" | "cutscenes" => {
            return (Category::Advanced, "Служебные модели".into())
        }
        "inventory" | "specifik" => "Предметы и реквизит",
        "airport" => "Аэропорт",
        "barware" => "Бар и посуда",
        "broken" => "Повреждённые предметы",
        "city" | "road" | "garage" => "Город и дороги",
        "doors" | "windows" => "Двери и окна",
        "furniture" => "Мебель",
        "drugsmaking" | "medecineware" | "sl_plant" => "Оборудование",
        "kitchenware" | "toiletware" => "Бытовые предметы",
        "lamp" => "Освещение",
        "militaryware" => "Военные декорации",
        "nature" | "ornamental_plant" => "Растения и природа",
        "office_elements" | "pictures" | "wallmark" => "Интерьер",
        "parts" => "Детали",
        "shopware" => "Магазин",
        _ => "Прочие декорации",
    };
    (Category::Props, name.into())
}
fn sound_group(p: &str) -> (Category, String) {
    let dir = folder(p);
    if p.contains("/-backup/") || p.contains("/_backup/") {
        return (Category::Advanced, "Резервные звуки".into());
    }
    if dir == "voices" {
        let sub = p.split('/').nth(2).unwrap_or("");
        let group = if let Some(id) = sub.strip_prefix("dlg").and_then(|v| v.parse::<u32>().ok()) {
            let low = id / 100 * 100;
            format!("Диалоги {low:05}–{:05}", low + 99)
        } else if sub.contains('.') || sub.is_empty() {
            "Отдельные реплики".into()
        } else {
            match sub {
                "player" => "Игрок / Сол Майерс",
                "generalactor" => "Общие реплики актёров",
                "passer by" | "passer-by" => "Прохожие",
                "people" => "Люди",
                "warrior" => "Бойцы",
                "aztech" => "Ацтеки",
                "indian" => "Индейцы",
                "julia" => "Юлия",
                "helicopter" => "Вертолёт",
                "net" => "Сетевые реплики",
                v => v,
            }
            .into()
        };
        return (Category::Voices, group);
    }
    let g = match dir.as_str() {
        "amb" => "Атмосфера",
        "animal" => "Животные",
        "bar_new" => "Бар",
        "city_sound" | "street" | "dvor" => "Улица и город",
        "cutscenes" => "Кат-сцены",
        "kichen" | "room" => "Интерьер",
        "menu" => "Интерфейс",
        "objects" => "Предметы",
        "steps" => "Шаги",
        "telefon" => "Телефон",
        "vehicles" => "Транспорт",
        "vodopad_reka" => "Вода",
        "weapons" => "Оружие",
        "music" => return (Category::Advanced, "Музыка игры".into()),
        _ => "Прочие звуки",
    };
    (Category::Sounds, g.into())
}
fn search(a: &Asset, label: &str, group: &str, q: &str) -> bool {
    q.is_empty()
        || label.to_lowercase().contains(q)
        || group.to_lowercase().contains(q)
        || a.name.to_lowercase().contains(q)
        || a.key.to_lowercase().contains(q)
        || a.relative
            .as_ref()
            .is_some_and(|s| s.to_lowercase().contains(q))
        || a.details.iter().any(|d| d.to_lowercase().contains(q))
}
impl Index {
    pub fn build(c: &Catalog) -> Self {
        let raw: HashSet<String> = c
            .assets
            .iter()
            .filter(|a| a.kind == Kind::Model)
            .filter_map(|a| a.relative.as_deref().map(norm))
            .collect();
        let skins: HashSet<String> = c
            .assets
            .iter()
            .filter(|a| a.kind == Kind::Skin)
            .filter_map(|a| a.relative.as_deref().map(norm))
            .collect();
        let map_levels: HashSet<String> = c
            .assets
            .iter()
            .filter(|a| a.kind == Kind::Cell)
            .filter_map(|a| a.relative.as_deref().map(norm))
            .collect();
        let cells: HashMap<u16, _> = c.cells.iter().map(|c| (c.smid, c)).collect();
        let mut represented = HashSet::new();
        let mut distinct = HashSet::new();
        let mut out = Self::default();
        for (i, a) in c
            .assets
            .iter()
            .enumerate()
            .filter(|(_, a)| a.kind == Kind::Sid)
        {
            let Some(m) = model::source(a) else { continue };
            let p = norm(&m.rf2);
            if !raw.contains(&p) {
                continue;
            }
            let skin = m.skin.as_deref().map(norm).unwrap_or_default();
            if !skin.is_empty() && !skins.contains(&skin) {
                continue;
            }
            // Same RF2/skin/name can intentionally represent distinct QRC part/animation variants.
            if !distinct.insert((p.clone(), skin, a.name.to_lowercase(), m.model_id)) {
                continue;
            }
            let (category, group) = model_group(&p);
            if category != Category::Advanced {
                represented.insert(p);
            }
            out.entries.push(Entry {
                asset: i,
                category,
                group,
                label: a.name.clone(),
            });
        }
        for (i, a) in c
            .assets
            .iter()
            .enumerate()
            .filter(|(_, a)| a.kind != Kind::Sid)
        {
            let path = a.relative.as_deref().map(norm).unwrap_or_default();
            let (category, group) = match a.kind {
                Kind::Cell => {
                    if path.is_empty() {
                        (Category::Advanced, "Клетки без геометрии".into())
                    } else {
                        let mut group = map_group(&path);
                        if group == "Ландшафт / дороги" {
                            if let Some(cell) = a
                                .key
                                .strip_prefix("smid:")
                                .and_then(|s| s.parse::<u16>().ok())
                                .and_then(|id| cells.get(&id))
                            {
                                let x = cell.col / 10 * 10;
                                let y = cell.row / 10 * 10;
                                group = format!(
                                    "Ландшафт · X {x:02}–{:02}, Y {y:02}–{:02}",
                                    x + 9,
                                    y + 9
                                );
                            }
                        }
                        (Category::Locations, group)
                    }
                }
                Kind::Level => {
                    if map_levels.contains(&path) {
                        (Category::Advanced, "Исходные уровни LV2".into())
                    } else {
                        (Category::Locations, "Отдельные уровни".into())
                    }
                }
                Kind::Model => {
                    if represented.contains(&path) {
                        (Category::Advanced, "Исходные модели RF2".into())
                    } else {
                        model_group(&path)
                    }
                }
                Kind::Animation => (Category::Animation, "Клипы".into()),
                Kind::Cutscene => (Category::Scenes, "Оригинальные сцены".into()),
                Kind::Particle => (
                    Category::Effects,
                    match folder(&path).as_str() {
                        "smoke" => "Дым",
                        "hit" => "Попадания",
                        "weapons" => "Оружие",
                        "cutscenes" => "Кат-сцены",
                        _ => "Общие эффекты",
                    }
                    .into(),
                ),
                Kind::Sound => sound_group(&path),
                Kind::Skin => (Category::Advanced, "Скины".into()),
                Kind::Texture => (Category::Advanced, "Текстуры".into()),
                Kind::Material => (Category::Advanced, "Материалы".into()),
                Kind::Sid => unreachable!(),
            };
            let label = if category == Category::Voices {
                let part = path.split('/').nth(2).unwrap_or("");
                if part.starts_with("dlg") {
                    format!("{} · {}", part.to_uppercase(), a.name)
                } else {
                    a.name.clone()
                }
            } else {
                a.name.clone()
            };
            out.entries.push(Entry {
                asset: i,
                category,
                group,
                label,
            });
        }
        let mut duplicate = HashMap::<(Category, String, String), usize>::new();
        for e in &out.entries {
            *duplicate
                .entry((e.category, e.group.clone(), e.label.to_lowercase()))
                .or_default() += 1;
        }
        for e in &mut out.entries {
            if duplicate[&(e.category, e.group.clone(), e.label.to_lowercase())] > 1
                && e.category != Category::Animation
            {
                let a = &c.assets[e.asset];
                let suffix = if a.kind == Kind::Sid {
                    a.key.to_uppercase()
                } else {
                    a.relative.as_deref().unwrap_or(&a.key).replace('\\', "/")
                };
                e.label = format!("{} · {}", e.label, suffix);
            }
        }
        out.entries.sort_by(|a, b| {
            a.category
                .cmp(&b.category)
                .then_with(|| a.group.cmp(&b.group))
                .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
        });
        out
    }
    pub fn groups<'a>(
        &'a self,
        c: &Catalog,
        category: Category,
        q: &str,
    ) -> BTreeMap<String, Vec<&'a Entry>> {
        let q = q.trim().to_lowercase();
        let mut groups = BTreeMap::<String, Vec<&Entry>>::new();
        for e in self.entries.iter().filter(|e| e.category == category) {
            if search(&c.assets[e.asset], &e.label, &e.group, &q) {
                groups.entry(e.group.clone()).or_default().push(e);
            }
        }
        groups
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn asset(kind: Kind, key: &str, name: &str, rel: Option<&str>, details: Vec<String>) -> Asset {
        Asset {
            kind,
            key: key.into(),
            name: name.into(),
            relative: rel.map(str::to_owned),
            details,
            size: 0,
            clip: None,
        }
    }
    #[test]
    fn exact_qrc_variants_are_not_deduplicated() {
        let mut c = Catalog::default();
        c.assets.push(asset(
            Kind::Model,
            "m",
            "model",
            Some("rf2/actors/shared.rf2"),
            vec![],
        ));
        for (sid, mid) in [(1, 15), (2, 15), (3, 40)] {
            c.assets.push(asset(
                Kind::Sid,
                &format!("sid:{sid}"),
                "Актёр",
                None,
                vec![
                    "RF2 / SKN: actors\\shared.rf2".into(),
                    format!("Model ID: {mid} • тип: 2"),
                ],
            ));
        }
        let index = Index::build(&c);
        let rows: Vec<_> = index
            .groups(&c, Category::Actors, "")
            .into_values()
            .flatten()
            .collect();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|e| c.assets[e.asset].key == "sid:1"));
        assert!(rows.iter().any(|e| c.assets[e.asset].key == "sid:3"));
    }
    #[test]
    fn semantic_paths_and_dedup() {
        let mut c = Catalog::default();
        let model = asset(
            Kind::Model,
            "m",
            "Robinson",
            Some("rf2/actors/rob.rf2"),
            vec![],
        );
        c.assets.push(model);
        for id in ["sid:1", "sid:2"] {
            c.assets.push(asset(
                Kind::Sid,
                id,
                "Робинсон",
                None,
                vec!["RF2 / SKN: actors\\rob.rf2".into()],
            ));
        }
        c.assets.push(asset(
            Kind::Sound,
            "v",
            "line",
            Some("sounds/voices/DLG00063/line.wav"),
            vec![],
        ));
        c.assets.push(asset(
            Kind::Sound,
            "s",
            "step",
            Some("sounds/STEPS/step.wav"),
            vec![],
        ));
        c.assets.push(asset(
            Kind::Model,
            "w",
            "gun",
            Some("rf2/weapons/prop.rf2"),
            vec![],
        ));
        let index = Index::build(&c);
        assert_eq!(
            index
                .groups(&c, Category::Actors, "")
                .values()
                .map(Vec::len)
                .sum::<usize>(),
            1
        );
        assert_eq!(index.groups(&c, Category::Voices, "dialog").len(), 0);
        assert_eq!(
            index
                .groups(&c, Category::Voices, "DLG00063")
                .values()
                .map(Vec::len)
                .sum::<usize>(),
            1
        );
        assert_eq!(
            index
                .groups(&c, Category::Sounds, "")
                .values()
                .map(Vec::len)
                .sum::<usize>(),
            1
        );
        assert_eq!(
            index
                .groups(&c, Category::Weapons, "")
                .values()
                .map(Vec::len)
                .sum::<usize>(),
            1
        );
        assert_eq!(
            index
                .groups(&c, Category::Advanced, "")
                .values()
                .map(Vec::len)
                .sum::<usize>(),
            1
        );
    }
}
