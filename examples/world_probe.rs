use vital_filmmaker::{asset::GameRoot, texture, world};
fn main() {
    let g = GameRoot::detect().unwrap();
    for name in std::env::args().skip(1) {
        match world::load_level(&g, &name) {
            Ok(s) => {
                let mut ok = 0;
                let mut bad = 0;
                for i in &s.batches {
                    if let Some(ref p) = i.material.texture {
                        match texture::load(p) {
                            Ok(_) => ok += 1,
                            Err(e) => {
                                bad += 1;
                                if bad < 4 {
                                    eprintln!("{}: {e}", p.display())
                                }
                            }
                        }
                    }
                }
                println!("{}: vertices={} triangles={} batches={} lightmaps={} min={:?} max={:?} missing={} decoded={} bad={}",s.name,s.vertices,s.triangles,s.batches.len(),s.lightmaps.len(),s.min,s.max,s.missing_mat,ok,bad)
            }
            Err(e) => eprintln!("{name}: {e}"),
        }
    }
}
