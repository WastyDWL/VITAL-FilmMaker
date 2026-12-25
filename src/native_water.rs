//! Native procedural water bump textures, regenerated deterministically.
//!
//! SDK dx8render.pdb `?CreateWaterTexture@VITALENGINE@@YIXXZ` identifies
//! DX8RENDER.DLL 0x610173C0. The pure pixel loops 0x61017416..0x610175AB
//! and 0x61017608..0x610177B0 were emulated read-only; the equations below
//! matched all 65,536 texels (both formats) byte-for-byte in an independent
//! implementation. No game code or assets are copied into this module.
//! Native SetCurrent (0x61035740/0x61035C00/0x61036090/0x61036610)
//! rotates the static displacement field by 9 rad/s. Ordinary WATER uses
//! BUMPINESS1; real MIRROR passes use BUMPINESS2. PSH 184/185/292/301
//! use signed TEXBEM; PSH 299 has the separate cube-normal texture.
use crate::texture::Texels;

pub const SIZE: usize = 256;
pub const ROTATION_RADIANS_PER_SECOND: f32 = 9.;

fn components(x: usize, y: usize) -> [f64; 2] {
    // Native float constants then x87 extended/double operations. Three
    // temporaries were explicitly stored as f32; preserving these boundaries
    // matters to the original truncation and signed-byte wrapping.
    let x = x as f64 / SIZE as f64 - 0.5;
    let y = y as f64 / SIZE as f64 - 0.5;
    let r = (x * x + y * y).sqrt() - 1.8_f32 as f64;
    let envelope = ((-5. * r).exp() as f32) as f64;
    let radial = r * 300.;
    let diagonal1 = (((x + y) * 150.) as f32) as f64;
    let diagonal2 = (((0.85_f32 as f64 * x - y) * 140.) as f32) as f64;
    let wave = |trig: fn(f64) -> f64| {
        // SDK's float-to-int helper truncates. Arithmetic intentionally wraps
        // to an 8-bit signed displacement *before* multiplying by 0.5.
        let a = (-64. * trig(radial) * envelope) as i32;
        let b = (16. * trig(diagonal2)) as i32;
        let c = (-32. * trig(diagonal1)) as i32;
        ((b - a - c) as i8) as f64 * 0.5
    };
    [wave(f64::sin), wave(f64::cos)]
}

/// SDK D3DFMT_V8U8 bit pattern (U is the low signed byte, V the high).
/// Preserve native signed addition/borrow in the original packed word.
pub fn v8u8_texel(x: usize, y: usize) -> [u8; 2] {
    let [high, low] = components(x % SIZE, y % SIZE);
    (((high as i32) << 8) + low as i32)
        .cast_unsigned()
        .to_le_bytes()[..2]
        .try_into()
        .unwrap()
}

/// SDK D3DFMT_A8R8G8B8 cube-normal bit pattern, byte order BGRA.
pub fn cube_texel(x: usize, y: usize) -> [u8; 4] {
    let [high, low] = components(x % SIZE, y % SIZE);
    let high = (high - 128.) as i32 as i8 as i32;
    let low = (low - 128.) as i32 as i8 as i32;
    (((((high << 8) + low) << 8) + 255) as u32).to_le_bytes()
}

/// Ordinary bump texture in the portable A8R8G8B8 GPU upload format.
/// R stores U+128, G stores V+128; shader decode:
/// `clamp((sample.rg*255-128)/127,-1,1)` (signed TEXBEM displacement).
/// This encoding preserves the generated signed bytes exactly.
pub fn bump_texture() -> Texels {
    let mut bgra = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let [u, v] = v8u8_texel(x, y);
            let unsigned = |s: u8| (s as i8 as i16 + 128) as u8;
            bgra.extend([0, unsigned(v), unsigned(u), 255]);
        }
    }
    Texels {
        w: SIZE as u32,
        h: SIZE as u32,
        bgra,
    }
}

/// Exact cube-normal texture for the SDK's WATER_VERTEXCOLOR_CUBEMIRROR.
pub fn cube_texture() -> Texels {
    let mut bgra = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            bgra.extend(cube_texel(x, y));
        }
    }
    Texels {
        w: SIZE as u32,
        h: SIZE as u32,
        bgra,
    }
}

/// Native texture-stage BUMPENVMAT00/01/10/11, row major. SDK uses
/// millisecond timer * 0.001f * 9. Use timeline seconds instead to preserve
/// deterministic frame seeking and MP4 export.
pub fn bump_matrix(seconds: f32, bumpiness: f32) -> [[f32; 2]; 2] {
    let (sin, cos) = (seconds * ROTATION_RADIANS_PER_SECOND).sin_cos();
    let (s, c) = (sin * bumpiness, cos * bumpiness);
    [[c, -s], [s, c]]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fnv1a(bytes: impl IntoIterator<Item = u8>) -> u64 {
        bytes.into_iter().fold(0xcbf29ce484222325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        })
    }
    #[test]
    fn exact_sdk_v8u8() {
        // Native emulated texture SHA256 9c2949ab5c74407c1090a0534eda103639395b2c5de22d780f52ae7d610891cf.
        assert_eq!(v8u8_texel(0, 0), [0xcb, 0x29]);
        assert_eq!(v8u8_texel(127, 127), [0xfe, 0x33]);
        assert_eq!(v8u8_texel(128, 128), [0x30, 0x12]);
        assert_eq!(v8u8_texel(255, 255), [0xe0, 0xca]);
        assert_eq!(
            fnv1a((0..SIZE).flat_map(|y| (0..SIZE).flat_map(move |x| v8u8_texel(x, y)))),
            0x052e55a1712727fd
        );
    }
    #[test]
    fn exact_sdk_cube_normal() {
        // Native emulated texture SHA256 1cb25067c2e6be39b36619fa20438a492a88f8ecb1f2d572991c5c16cbb67ff3.
        assert_eq!(cube_texel(0, 0), [0xff, 0x4b, 0xab, 0xff]);
        assert_eq!(cube_texel(128, 128), [0xff, 0xb1, 0x92, 0xff]);
        assert_eq!(cube_texel(255, 255), [0xff, 0x60, 0x4b, 0]);
        assert_eq!(fnv1a(cube_texture().bgra), 0x0ecfe216780f0158);
    }
    #[test]
    fn upload_and_animation() {
        let t = bump_texture();
        assert_eq!((t.w, t.h), (256, 256));
        assert_eq!(&t.bgra[..4], &[0, 169, 75, 255]);
        assert_eq!(fnv1a(t.bgra), 0xb7e41177d55302e1);
        assert_eq!(bump_matrix(0., 0.04), [[0.04, -0.], [0., 0.04]]);
        let q = bump_matrix(std::f32::consts::FRAC_PI_2 / 9., 0.06);
        assert!((q[0][0]).abs() < 1e-6);
        assert!((q[0][1] + 0.06).abs() < 1e-6);
        assert!((q[1][0] - 0.06).abs() < 1e-6);
    }
}
