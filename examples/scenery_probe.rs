use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    model::{self, PlacedResolution},
    world,
};
fn main() {
    let g = GameRoot::detect().unwrap();
    let cat = Catalog::load(&g).unwrap();
    let s = world::load_region(&g, &cat.cells, 3594, 1).unwrap();
    let sid: std::collections::HashMap<u32, _> = cat
        .assets
        .iter()
        .filter(|a| a.kind == Kind::Sid)
        .filter_map(|a| Some((a.key.strip_prefix("sid:")?.parse().ok()?, a)))
        .collect();
    let (mut visible, mut hidden, mut missing, mut doors) = (0, 0, 0, 0);
    for e in &s.entities {
        match model::placed_source(e, sid.get(&e.sid).copied()) {
            PlacedResolution::Visible(m) => {
                visible += 1;
                if e.class == "andr" {
                    doors += 1;
                }
                if e.smid == 3722 && e.pid == 115 {
                    println!(
                        "PID {} SID {} stale={} resolved={}",
                        e.pid, e.sid, e.model, m.rf2
                    );
                }
                assert!(!m.rf2.to_ascii_lowercase().starts_with("rf2/actors/"));
                assert!(!m.rf2.to_ascii_lowercase().starts_with("rf2/vehicles/"));
            }
            PlacedResolution::Hidden => hidden += 1,
            PlacedResolution::Missing => missing += 1,
        }
    }
    println!(
        "Total={} scenery={} excluded={} unresolved={} doors={}",
        s.entities.len(),
        visible,
        hidden,
        missing,
        doors
    );
    let e = s
        .entities
        .iter()
        .find(|e| e.pid == 115 && e.class == "andr" && e.sid == 443)
        .unwrap();
    let PlacedResolution::Visible(m) = model::placed_source(e, sid.get(&e.sid).copied()) else {
        panic!("Door hidden")
    };
    assert_eq!(m.rf2.to_ascii_lowercase(), "rf2/doors/bur_doormain.rf2");
    println!("Door PID115 actual {}", m.rf2);
}
