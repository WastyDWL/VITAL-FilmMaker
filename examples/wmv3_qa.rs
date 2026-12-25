//! Actual local WMV9 encoder proof: silent synthetic color bars in motion.
use vital_filmmaker::wmv3::Wmv3Encoder;
fn main() {
    let path = std::path::PathBuf::from(std::env::args_os().nth(1).expect("WMV destination"));
    let (w, h) = (800usize, 600usize);
    let mut enc = Wmv3Encoder::new(&path, w as u32, h as u32, 25, 2_000_000).unwrap();
    let mut frame = vec![0u8; w * h * 4];
    for i in 0..50usize {
        for y in 0..h {
            for x in 0..w {
                let p = (y * w + x) * 4;
                let b = ((x + i * 6) / 100) % 8;
                let c = if y < 50 {
                    if x < i * w / 50 {
                        [255, 255, 255, 255]
                    } else {
                        [0, 0, 0, 255]
                    }
                } else {
                    [
                        if b & 1 != 0 { 255 } else { 0 },
                        if b & 2 != 0 { 255 } else { 0 },
                        if b & 4 != 0 { 255 } else { 0 },
                        255,
                    ]
                };
                frame[p..p + 4].copy_from_slice(&c);
            }
        }
        enc.write_bgra(&frame).unwrap();
    }
    enc.finish().unwrap();
    println!("Actual WMV3 writer: {}", path.display());
}
