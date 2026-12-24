use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    model::{source, ActorModel},
};
fn main() {
    let g = GameRoot::detect().unwrap();
    let cat = Catalog::load(&g).unwrap();
    for a in cat
        .assets
        .iter()
        .filter(|a| a.kind == Kind::Sid && a.name.to_lowercase().contains("томпсон"))
    {
        println!("{} {} {:?}", a.key, a.name, a.details);
        if let Some(src) = source(a) {
            let c: Vec<_> = cat
                .assets
                .iter()
                .filter(|x| {
                    x.kind == Kind::Animation
                        && x.relative
                            .as_deref()
                            .is_some_and(|p| p.eq_ignore_ascii_case(&src.rf2))
                })
                .collect();
            println!("Source {:?} clips {}", src, c.len());
            if let Ok(m) = ActorModel::load(&g, src) {
                println!("Tape frames {:?}", m.tape.as_ref().map(|t| t.frames()));
                for clip in c.iter().take(6) {
                    println!("{} {:?}", clip.name, clip.clip)
                }
            }
        }
    }
}
