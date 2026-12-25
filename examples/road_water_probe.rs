use std::collections::BTreeMap;
use vital_filmmaker::{
    asset::{Catalog, GameRoot},
    world,
};
fn main() {
    let g = GameRoot::detect().unwrap();
    let cat = Catalog::load(&g).unwrap();
    let s = world::load_region(&g, &cat.cells, 3594, 1).unwrap();
    let mut counts = BTreeMap::new();
    let mut max = BTreeMap::<String, Vec<(f32, [f32; 3])>>::new();
    for b in &s.batches {
        if b.material.water.is_some() {
            continue;
        }
        let tex = b
            .material
            .texture
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|p| p.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        for t in b.indices.chunks_exact(3) {
            let v = [
                b.vertices[t[0] as usize].position,
                b.vertices[t[1] as usize].position,
                b.vertices[t[2] as usize].position,
            ];
            let lo = v.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
            let hi = v.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
            if lo < -1. && hi > -1. {
                *counts.entry(tex.clone()).or_insert(0usize) += 1;
                let p = std::array::from_fn(|j| (v[0][j] + v[1][j] + v[2][j]) / 3.);
                max.entry(tex.clone()).or_default().push((lo, p));
            }
        }
    }
    println!("Road triangles crossing y=-1: {counts:?}");
    for (k, v) in max.iter_mut() {
        v.sort_by(|a, b| b.0.total_cmp(&a.0));
        println!("{k}: {:?}", &v[..v.len().min(5)]);
    }
    for e in s
        .entities
        .iter()
        .filter(|e| e.class.eq_ignore_ascii_case("extA"))
    {
        println!(
            "Water level PID {} origin {:?} scale {:?} model {}",
            e.pid, e.origin, e.scale, e.model
        );
    }
}
