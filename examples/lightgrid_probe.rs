use vital_filmmaker::{asset::GameRoot, lightgrid::Grid};
fn main() {
    let g = GameRoot::detect().unwrap();
    let b = std::fs::read(g.0.join("lev/cty_puerto_sombra/cty_puerto_sombra_p4.lv2")).unwrap();
    let grid = Grid::from_lv2(&b).unwrap();
    for p in [
        [0., 0., 0.],
        [6009.6968, 1933.5505, -7464.6284],
        [-9000., 500., 7000.],
    ] {
        let v = grid.sample(p).unwrap();
        println!(
            "{p:?} ambient={:?} direct={:?} dir={:?}",
            v.ambient.map(|v| v * 255.),
            v.direct.map(|v| v * 255.),
            v.direction
        );
    }
}
