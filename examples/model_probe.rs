use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    model::{source, ActorModel},
};
fn main() {
    let g = GameRoot::detect().unwrap();
    let c = Catalog::load(&g).unwrap();
    for key in ["sid:761", "sid:78", "sid:32", "sid:179", "sid:5991"] {
        let a = c
            .assets
            .iter()
            .find(|a| a.kind == Kind::Sid && a.key == key)
            .unwrap();
        match ActorModel::load(&g, source(a).unwrap()) {
            Ok(m) => {
                println!("{key} {} vertices={} tris={} missing={} min={:?} max={:?} bones={:?} frames={:?}",a.name,m.mesh.vertices,m.mesh.triangles,m.mesh.missing_mat,m.mesh.min,m.mesh.max,m.tape.as_ref().map(|s|s.bones()),m.tape.as_ref().map(|s|s.frames()));
                if m.tape.as_ref().is_some_and(|t| t.frames() > 10) {
                    let v = m.posed_vertices(10);
                    println!("pose={:?}", v.as_ref().map(|s| s.len()));
                }
            }
            Err(e) => println!("{key} {e}"),
        }
    }
}
