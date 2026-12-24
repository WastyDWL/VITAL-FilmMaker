use vital_filmmaker::asset::{Catalog, GameRoot, Kind};
fn main() {
    let g = GameRoot::detect().unwrap();
    let c = Catalog::load(&g).unwrap();
    for a in c
        .assets
        .iter()
        .filter(|a| a.kind == Kind::Animation && a.clip.as_ref().is_some_and(|c| c.model_id == 126))
        .take(15)
    {
        println!("{} | {:?} | {:?}", a.name, a.relative, a.clip)
    }
}
