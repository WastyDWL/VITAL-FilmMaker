use vital_filmmaker::{
    asset::{Catalog, GameRoot},
    cutscene::SceneAnchor,
    model::{ActorModel, ModelRef},
    world,
};
fn ground(scene: &world::MeshScene, x: f32, z: f32) -> Vec<f32> {
    let mut y = vec![];
    for b in &scene.batches {
        for tri in b.indices.chunks_exact(3) {
            let [a, c, d] = [
                b.vertices[tri[0] as usize].position,
                b.vertices[tri[1] as usize].position,
                b.vertices[tri[2] as usize].position,
            ];
            let den = (c[2] - d[2]) * (a[0] - d[0]) + (d[0] - c[0]) * (a[2] - d[2]);
            if den.abs() < 1e-7 {
                continue;
            }
            let u = ((c[2] - d[2]) * (x - d[0]) + (d[0] - c[0]) * (z - d[2])) / den;
            let v = ((d[2] - a[2]) * (x - d[0]) + (a[0] - d[0]) * (z - d[2])) / den;
            let w = 1. - u - v;
            if u >= -0.0001 && v >= -0.0001 && w >= -0.0001 {
                y.push(a[1] * u + c[1] * v + d[1] * w)
            }
        }
    }
    y.sort_by(|a, b| a.total_cmp(b));
    y.dedup_by(|a, b| (*a - *b).abs() < 0.03);
    y
}
fn main() {
    let g = GameRoot::detect().unwrap();
    let cat = Catalog::load(&g).unwrap();
    let spec = cat.scenes.iter().find(|s| s.name == "10").unwrap();
    let cell = cat.cells.iter().find(|c| c.smid == 1081).unwrap();
    let anchor = SceneAnchor::for_cell(cell, cell);
    let scene = world::load_region(&g, &cat.cells, 1081, 1).unwrap();
    println!(
        "cell {:?} offset {:?}, map bounds {:?} {:?}",
        cell, anchor.offset, scene.min, scene.max
    );
    let k = vital_filmmaker::cutscene::import_native_camera(&g, spec, anchor).unwrap();
    for rel in spec.actors.iter().filter(|r| {
        r.to_ascii_lowercase().contains("hero") || r.to_ascii_lowercase().contains("doctor")
    }) {
        let model = ActorModel::load(
            &g,
            ModelRef {
                rf2: rel.clone(),
                skin: None,
                model_id: None,
            },
        )
        .unwrap();
        let tape = model.tape.as_ref().unwrap();
        let zi = tape
            .bone_info()
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case("PORT_ZERO"))
            .unwrap();
        println!("{} frames={}", rel, tape.frames());
        for f in [1u16, 150, 270, 400, 600, 900, 1200, 1500, 1800, 2100, 2200] {
            let (skin, bones) = tape.evaluate(f.min(tape.frames() - 1), false, &[]).unwrap();
            let mut lo = [1e9f32; 3];
            let mut hi = [-1e9f32; 3];
            for q in model.skin_with_matrices(&skin).unwrap().iter().flatten() {
                for i in 0..3 {
                    lo[i] = lo[i].min(q.position[i]);
                    hi[i] = hi[i].max(q.position[i]);
                }
            }
            let z = bones[zi][3];
            let p = [(lo[0] + hi[0]) / 2., lo[1], (lo[2] + hi[2]) / 2.];
            let comp = [p[0] - z[0], p[1] - z[1], p[2] - z[2]];
            println!(
                "f={:4} cam={:?} port={:?} raw={:?} ground={:?} comp={:?} ground={:?}",
                f,
                k[(f - 1) as usize].position,
                &z[..3],
                p,
                ground(&scene, p[0], p[2]),
                comp,
                ground(&scene, comp[0], comp[2])
            );
        }
    }
}
