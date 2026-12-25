use vital_filmmaker::{
    asset::{Catalog, GameRoot},
    world,
};
fn main() {
    let g = GameRoot::detect().unwrap();
    let cat = Catalog::load(&g).unwrap();
    let s = world::load_region(&g, &cat.cells, 3594, 1).unwrap();
    for (i, b) in s.batches.iter().enumerate() {
        if b.material.water.is_none() {
            continue;
        }
        let mut mn = [f32::INFINITY; 3];
        let mut mx = [f32::NEG_INFINITY; 3];
        for v in &b.vertices {
            for j in 0..3 {
                mn[j] = mn[j].min(v.position[j]);
                mx[j] = mx[j].max(v.position[j]);
            }
        }
        println!(
            "{i} {} reflection={} tri={} min={mn:?} max={mx:?} water={:x?} base={:?} refl={:?}",
            b.material.name,
            b.material.water_reflection,
            b.indices.len() / 3,
            b.material.water,
            b.material.texture.as_ref().and_then(|p| p.file_name()),
            b.material.secondary.as_ref().and_then(|p| p.file_name())
        );
    }
}
