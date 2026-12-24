use vital_filmmaker::asset::{Catalog, GameRoot, Kind};
fn main() {
    let g = GameRoot::detect().unwrap();
    let c = Catalog::load(&g).unwrap();
    for s in c
        .assets
        .iter()
        .filter(|a| {
            a.kind == Kind::Sid
                && (a.name == "Driver"
                    || a.name == "Автобус"
                    || a.name.contains("Педро")
                    || a.name.contains("Майерс"))
        })
        .take(15)
    {
        println!("{} | {} | {:?}", s.key, s.name, s.details)
    }
}
