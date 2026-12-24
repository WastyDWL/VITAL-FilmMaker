use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    model::{source, ActorModel},
};
fn main() {
    let g = GameRoot::detect().unwrap();
    let c = Catalog::load(&g).unwrap();
    for key in ["sid:78", "sid:761"] {
        let a = c
            .assets
            .iter()
            .find(|a| a.kind == Kind::Sid && a.key == key)
            .unwrap();
        let m = ActorModel::load(&g, source(a).unwrap()).unwrap();
        for frame in [0, 10, 20] {
            let p = m.posed_vertices(frame).unwrap();
            let mut lo = [f32::INFINITY; 3];
            let mut hi = [f32::NEG_INFINITY; 3];
            for v in p.iter().flatten() {
                for k in 0..3 {
                    lo[k] = lo[k].min(v.position[k]);
                    hi[k] = hi[k].max(v.position[k]);
                }
            }
            println!("{key} frame={frame} bounds={lo:?} {hi:?}");
        }
    }
}
