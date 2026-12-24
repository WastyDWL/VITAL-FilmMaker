use vital_filmmaker::{
    asset::{Catalog, GameRoot},
    browser::{Category, Index},
};
fn main() {
    let g = GameRoot::detect().unwrap();
    let cat = Catalog::load(&g).unwrap();
    let index = Index::build(&cat);
    println!(
        "game catalog: {} raw assets; {} world cells",
        cat.assets.len(),
        cat.cells.len()
    );
    for k in Category::ALL {
        let groups = index.groups(&cat, k, "");
        let count = groups.values().map(Vec::len).sum::<usize>();
        println!("{k:?}: {count} entries / {} groups", groups.len());
        for (name, items) in groups.iter().take(6) {
            println!(
                "  {name}: {} | {}",
                items.len(),
                items
                    .iter()
                    .take(3)
                    .map(|a| a.label.as_str())
                    .collect::<Vec<_>>()
                    .join(" / ")
            )
        }
        assert!(count > 0);
    }
    for (k, q) in [
        (Category::Actors, "Томпсон"),
        (Category::Transport, "Автобус"),
        (Category::Voices, "DLG00063"),
        (Category::Locations, "PuertoSombra4"),
    ] {
        let groups = index.groups(&cat, k, q);
        println!(
            "search {k:?} {q}: {}",
            groups.values().map(Vec::len).sum::<usize>()
        );
    }
}
