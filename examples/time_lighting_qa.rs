use vital_filmmaker::{
    asset::{Catalog, GameRoot},
    lightgrid, world,
};
fn near(a: [f32; 3], b: [f32; 3]) {
    for i in 0..3 {
        assert!((a[i] - b[i]).abs() < 0.00005, "{a:?} != {b:?}");
    }
}
fn main() {
    let game = GameRoot::detect().unwrap();
    let rel = "lev/cty_puerto_sombra/cty_puerto_sombra_p4.lv2";
    let mesh = world::load_level(&game, rel).unwrap();
    let mut counts = [0usize; 4];
    let mut sums = [[0u64; 3]; 2];
    for b in &mesh.batches {
        assert_eq!(b.vertices.len(), b.time_colors.len());
        for c in &b.time_colors {
            counts[usize::from(c.day.is_some()) + 2 * usize::from(c.night.is_some())] += 1;
            for (j, v) in [c.day, c.night].into_iter().enumerate() {
                if let Some(v) = v {
                    for i in 0..3 {
                        sums[j][i] += v[i] as u64;
                    }
                }
            }
        }
    }
    // Independently computed from bp-lua/tools/lv2/lv2.py original raw LV2 streams.
    assert_eq!(counts, [4993, 0, 44282, 39064]);
    assert_eq!(
        sums,
        [[3458166, 3428849, 3545818], [7427945, 7785813, 7441671]]
    );
    println!("P4 vertex color presence (none,day,night,both) {counts:?}; channel sums {sums:?}");
    let g = &mesh.grids[0].grid;
    let p = g.sample_pair([1234., 100., 5678.]).unwrap();
    // Independent source decoder lightgrid.py.
    near(
        p.day.ambient,
        [75.710625, 74.6422, 76.805425].map(|v| v / 255.),
    );
    near(
        p.day.direct,
        [214.26225, 216.181225, 185.275275].map(|v| v / 255.),
    );
    near(p.day.direction, [0.3802812, -0.6914594, 0.4910081]);
    near(
        p.night.ambient,
        [45.4602, 52.8252, 66.2652].map(|v| v / 255.),
    );
    near(
        p.night.direct,
        [104.84925, 89.47515, 35.365725].map(|v| v / 255.),
    );
    near(p.night.direction, [-0.47222805, -0.6102842, -0.10119983]);
    println!("P4 sampled original day {:?}, night {:?}", p.day, p.night);
    let w = lightgrid::sample_world_pair(&mesh.grids, [12.34, 1., 56.78]).unwrap();
    near(w.night.direct, p.night.direct);
    let n = w.blend([0.; 3], [1.; 3]);
    assert!(n.direct[0] > 0.4);
    let cat = Catalog::load(&game).unwrap();
    let cell = cat
        .cells
        .iter()
        .find(|c| c.level.to_lowercase().contains("cty_puerto_sombra_p4.lv2"))
        .unwrap();
    let region = world::load_region(&game, &cat.cells, cell.smid, 1).unwrap();
    assert!(region.cells > 1);
    assert!(region
        .batches
        .iter()
        .all(|b| b.vertices.len() == b.time_colors.len()));
    println!(
        "{} original cells, {} vertex colors preserved",
        region.cells, region.vertices
    );
}
