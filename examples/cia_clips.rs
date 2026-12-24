use vital_filmmaker::asset::{Catalog, GameRoot, Kind};
fn main() {
    let g = GameRoot::detect().unwrap();
    let cat = Catalog::load(&g).unwrap();
    let mut map = std::collections::BTreeMap::new();
    for a in cat.assets.iter().filter(|a| {
        a.kind == Kind::Animation
            && a.relative
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case("rf2/actors/kir_cia.RF2"))
    }) {
        let c = a.clip.as_ref().unwrap();
        let e = map.entry(c.model_id).or_insert((0, 0));
        e.0 += 1;
        if c.first < 1601 && c.last < 1601 {
            e.1 += 1;
        }
    }
    println!("CIA animation groups: {:?}", map);
}
