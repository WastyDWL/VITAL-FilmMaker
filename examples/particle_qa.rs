use vital_filmmaker::{
    asset::{Catalog, GameRoot, Kind},
    particle::ParticleLibrary,
};
fn main() {
    let game = GameRoot::detect().unwrap();
    let lib = ParticleLibrary::new(&game.0).unwrap();
    let cat = Catalog::load(&game).unwrap();
    let mut count = 0;
    let mut renderable = 0;
    let mut warnings = 0;
    let mut missing = Vec::new();
    let mut blank = Vec::new();
    let mut sparks = 0;
    for a in cat.assets.iter().filter(|a| a.kind == Kind::Particle) {
        count += 1;
        let rel = a.relative.as_deref().unwrap();
        match lib.load(rel) {
            Ok(e) => {
                warnings += e.warnings.len();
                let mut sprites = 0;
                for t in [0., 0.02, 0.07, 0.1, 0.25, 0.5, 1., 2., 4., 8., 16.] {
                    let s = e.sample(t, 1);
                    sprites = sprites.max(s.len());
                    for v in s {
                        assert!(v.frame < e.emitters[v.emitter].textures.len());
                        assert!(v
                            .position
                            .iter()
                            .chain(v.size.iter())
                            .all(|x| x.is_finite()));
                    }
                }
                if sprites > 0 {
                    renderable += 1;
                } else {
                    blank.push(rel);
                }
                sparks += sprites;
            }
            Err(err) => missing.push((rel, err.to_string())),
        }
    }
    println!("PPR: {count} original files; preview sprites in {renderable}; total peak sprites {sparks}; {warnings} unsupported/missing notes");
    println!("Blank: {blank:?}, failed: {missing:?}");
    assert_eq!(count, 130);
    assert_eq!(renderable, count);
}
