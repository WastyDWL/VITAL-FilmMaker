use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    world,
};
fn main() {
    let g = GameRoot::detect().unwrap();
    let c = Catalog::load(&g).unwrap();
    let center = c.cells.iter().find(|c| c.smid == 3594).unwrap();
    let m = world::load_region(&g, &c.cells, center.smid, 1).unwrap();
    let mut counts = std::collections::BTreeMap::new();
    for e in &m.entities {
        *counts.entry(e.class.clone()).or_insert(0) += 1;
    }
    println!(
        "cells={} entities={} counts={:?}",
        m.cells,
        m.entities.len(),
        counts
    );
    let n = c.assets.iter().filter(|x| x.kind == Kind::Sid).count();
    println!("SID count={n}");
}
