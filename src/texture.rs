use std::{fs, io, path::Path};
#[derive(Clone, Debug)]
pub struct Texels {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}
fn bad(t: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, t)
}
fn u16(b: &[u8], p: usize) -> io::Result<u16> {
    b.get(p..p + 2)
        .map(|p| u16::from_le_bytes(p.try_into().unwrap()))
        .ok_or_else(|| bad("texture u16"))
}
fn u32(b: &[u8], p: usize) -> io::Result<u32> {
    b.get(p..p + 4)
        .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
        .ok_or_else(|| bad("texture u32"))
}
fn size(w: u32, h: u32) -> io::Result<usize> {
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return Err(bad("texture dimensions"));
    }
    Ok(w as usize * h as usize)
}
fn pix(b: &[u8], p: &mut usize, bpp: usize) -> io::Result<[u8; 4]> {
    let s = b
        .get(*p..*p + bpp)
        .ok_or_else(|| bad("texture pixels truncated"))?;
    *p += bpp;
    Ok(match bpp {
        1 => [s[0], s[0], s[0], 255],
        2 => {
            let v = u16::from_le_bytes(s.try_into().unwrap());
            [
                ((v & 31) * 255 / 31) as u8,
                (((v >> 5) & 31) * 255 / 31) as u8,
                (((v >> 10) & 31) * 255 / 31) as u8,
                255,
            ]
        }
        3 => [s[0], s[1], s[2], 255],
        4 => [s[0], s[1], s[2], s[3]],
        _ => return Err(bad("unsupported pixel size")),
    })
}
pub fn tga(b: &[u8]) -> io::Result<Texels> {
    if b.len() < 18 {
        return Err(bad("TGA header"));
    }
    let id = b[0] as usize;
    let kind = b[2];
    if !matches!(kind, 1 | 2 | 3 | 9 | 10 | 11) {
        return Err(bad("TGA type"));
    }
    let w = u16(b, 12)? as u32;
    let h = u16(b, 14)? as u32;
    let n = size(w, h)?;
    let bpp = (b[16] as usize + 7) / 8;
    let mut p = 18 + id;
    let first = u16(b, 3)? as usize;
    let count = u16(b, 5)? as usize;
    let map_bpp = (b[7] as usize + 7) / 8;
    let mut map = vec![];
    if b[1] == 1 {
        for _ in 0..count {
            map.push(pix(b, &mut p, map_bpp)?);
        }
    }
    let mut output = Vec::with_capacity(n * 4);
    let next = |p: &mut usize| -> io::Result<[u8; 4]> {
        if matches!(kind, 1 | 9) {
            let s = b.get(*p..*p + bpp).ok_or_else(|| bad("indexed TGA"))?;
            *p += bpp;
            let v = if bpp == 1 {
                s[0] as usize
            } else {
                u16::from_le_bytes(s.try_into().map_err(|_| bad("TGA index"))?) as usize
            };
            map.get(v.checked_sub(first).ok_or_else(|| bad("TGA palette"))?)
                .copied()
                .ok_or_else(|| bad("TGA palette"))
        } else {
            pix(b, p, bpp)
        }
    };
    while output.len() < n * 4 {
        let (run, repeated) = if kind >= 9 {
            let v = *b.get(p).ok_or_else(|| bad("TGA RLE"))?;
            p += 1;
            ((v & 127) as usize + 1, v & 128 != 0)
        } else {
            (1, false)
        };
        if output.len() / 4 + run > n {
            return Err(bad("TGA RLE overflow"));
        }
        if repeated {
            let p = next(&mut p)?;
            for _ in 0..run {
                output.extend(p)
            }
        } else {
            for _ in 0..run {
                output.extend(next(&mut p)?);
            }
        }
    }
    let top = b[17] & 0x20 != 0;
    let right = b[17] & 0x10 != 0;
    if !top || right {
        let old = output;
        output = vec![0; n * 4];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let sx = if right { w as usize - 1 - x } else { x };
                let sy = if top { y } else { h as usize - 1 - y };
                let a = (sy * w as usize + sx) * 4;
                let c = (y * w as usize + x) * 4;
                output[c..c + 4].copy_from_slice(&old[a..a + 4])
            }
        }
    }
    Ok(Texels { w, h, bgra: output })
}
pub fn bmp(b: &[u8]) -> io::Result<Texels> {
    if b.get(..2) != Some(b"BM") || b.len() < 54 {
        return Err(bad("BMP header"));
    }
    let w = u32(b, 18)?;
    let hs = u32(b, 22)? as i32;
    let h = hs.unsigned_abs();
    let n = size(w, h)?;
    let bits = u16(b, 28)? as usize;
    if u32(b, 30)? != 0 || !matches!(bits, 8 | 24 | 32) {
        return Err(bad("BMP encoding"));
    }
    let o = u32(b, 10)? as usize;
    let row = (w as usize * (bits / 8) + 3) & !3;
    let mut out = vec![0; n * 4];
    for y in 0..h as usize {
        let sy = if hs < 0 { y } else { h as usize - 1 - y };
        for x in 0..w as usize {
            let p = o + sy * row + x * (bits / 8);
            let i = (y * w as usize + x) * 4;
            let c = if bits == 8 {
                let index = *b.get(p).ok_or_else(|| bad("BMP index"))? as usize;
                let j = 14 + u32(b, 14)? as usize + index * 4;
                let q = b.get(j..j + 4).ok_or_else(|| bad("BMP palette"))?;
                [q[0], q[1], q[2], 255]
            } else {
                let mut p = p;
                pix(b, &mut p, bits / 8)?
            };
            out[i..i + 4].copy_from_slice(&c)
        }
    }
    Ok(Texels { w, h, bgra: out })
}
fn rgb565(c: u16) -> [u8; 4] {
    [
        ((c & 31) * 255 / 31) as u8,
        (((c >> 5) & 63) * 255 / 63) as u8,
        (((c >> 11) & 31) * 255 / 31) as u8,
        255,
    ]
}
fn bc_color(b: &[u8], force4: bool) -> io::Result<[[u8; 4]; 4]> {
    let a = u16(b, 0)?;
    let c = u16(b, 2)?;
    let x = rgb565(a);
    let y = rgb565(c);
    let mut p = [x, y, [0; 4], [0; 4]];
    if a > c || force4 {
        for k in 0..3 {
            p[2][k] = ((2 * x[k] as u16 + y[k] as u16) / 3) as u8;
            p[3][k] = ((x[k] as u16 + 2 * y[k] as u16) / 3) as u8
        }
        p[2][3] = 255;
        p[3][3] = 255
    } else {
        for k in 0..3 {
            p[2][k] = ((x[k] as u16 + y[k] as u16) / 2) as u8
        }
        p[2][3] = 255
    }
    Ok(p)
}
pub fn dds(b: &[u8]) -> io::Result<Texels> {
    if b.get(..4) != Some(b"DDS ") || b.len() < 128 {
        return Err(bad("DDS header"));
    }
    let h = u32(b, 12)?;
    let w = u32(b, 16)?;
    let n = size(w, h)?;
    let tag = b.get(84..88).ok_or_else(|| bad("DDS format"))?;
    if !matches!(tag, b"DXT1" | b"DXT3" | b"DXT5") {
        // Uncompressed RGBA with explicit bit masks (common A8R8G8B8).
        let bits = u32(b, 88)? as usize;
        if !matches!(bits, 24 | 32) {
            return Err(bad("DDS format unsupported"));
        }
        let masks = [u32(b, 100)?, u32(b, 96)?, u32(b, 92)?, u32(b, 104)?];
        let mut out = vec![0; n * 4];
        let stride = bits / 8;
        for i in 0..n {
            let s = b
                .get(128 + i * stride..128 + (i + 1) * stride)
                .ok_or_else(|| bad("DDS truncated"))?;
            let mut v = 0u32;
            for (j, &x) in s.iter().enumerate() {
                v |= (x as u32) << (j * 8)
            }
            for c in 0..4 {
                let m = masks[c];
                out[i * 4 + c] = if m == 0 {
                    255
                } else {
                    let sh = m.trailing_zeros();
                    let max = m >> sh;
                    (((v & m) >> sh) as u64 * 255 / max as u64) as u8
                }
            }
        }
        return Ok(Texels { w, h, bgra: out });
    }
    let mut out = vec![0; n * 4];
    let bw = (w as usize + 3) / 4;
    let bh = (h as usize + 3) / 4;
    let len = if tag == b"DXT1" { 8 } else { 16 };
    for by in 0..bh {
        for bx in 0..bw {
            let at = 128 + (by * bw + bx) * len;
            let s = b
                .get(at..at + len)
                .ok_or_else(|| bad("DDS blocks truncated"))?;
            let off = if len == 8 { 0 } else { 8 };
            let palette = bc_color(&s[off..], len == 16)?;
            let bits = u32(s, off + 4)?;
            let mut al = [255u8; 16];
            if tag == b"DXT3" {
                for i in 0..16 {
                    al[i] = ((s[i / 2] >> ((i % 2) * 4)) & 15) * 17
                }
            } else if tag == b"DXT5" {
                let a = s[0];
                let z = s[1];
                let mut tab = [0u8; 8];
                tab[0] = a;
                tab[1] = z;
                if a > z {
                    for i in 1..=6 {
                        tab[i + 1] = (((7 - i) as u16 * a as u16 + i as u16 * z as u16) / 7) as u8
                    }
                } else {
                    for i in 1..=4 {
                        tab[i + 1] = (((5 - i) as u16 * a as u16 + i as u16 * z as u16) / 5) as u8
                    }
                    tab[6] = 0;
                    tab[7] = 255
                }
                let mut bits = 0u64;
                for i in 0..6 {
                    bits |= (s[2 + i] as u64) << (8 * i)
                }
                for i in 0..16 {
                    al[i] = tab[((bits >> (3 * i)) & 7) as usize]
                }
            }
            for i in 0..16 {
                let x = bx * 4 + i % 4;
                let y = by * 4 + i / 4;
                if x >= w as usize || y >= h as usize {
                    continue;
                }
                let mut c = palette[((bits >> (i * 2)) & 3) as usize];
                if len == 16 {
                    c[3] = al[i]
                }
                let p = (y * w as usize + x) * 4;
                out[p..p + 4].copy_from_slice(&c)
            }
        }
    }
    Ok(Texels { w, h, bgra: out })
}
pub fn load(p: &Path) -> io::Result<Texels> {
    let b = fs::read(p)?;
    let ext = p
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "tga" => tga(&b),
        "bmp" => bmp(&b),
        "dds" => dds(&b),
        _ => Err(bad("Unsupported original texture format")),
    }
}
pub fn white() -> Texels {
    Texels {
        w: 1,
        h: 1,
        bgra: vec![255; 4],
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tga_pixel() {
        let mut b = vec![0; 18];
        b[2] = 2;
        b[12] = 1;
        b[14] = 1;
        b[16] = 24;
        b.extend([1, 2, 3]);
        assert_eq!(tga(&b).unwrap().bgra, [1, 2, 3, 255]);
    }
}

/// Box-filtered mip level; alpha is filtered with the texture, not invented.
pub fn downsample(t: &Texels) -> Texels {
    let w = (t.w / 2).max(1);
    let h = (t.h / 2).max(1);
    let mut bgra = vec![0; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let mut sum = 0u32;
                for dy in 0..2 {
                    for dx in 0..2 {
                        let sx = (x * 2 + dx).min(t.w - 1);
                        let sy = (y * 2 + dy).min(t.h - 1);
                        sum += t.bgra[((sy * t.w + sx) * 4 + c) as usize] as u32;
                    }
                }
                bgra[((y * w + x) * 4 + c) as usize] = ((sum + 2) / 4) as u8;
            }
        }
    }
    Texels { w, h, bgra }
}
pub fn layer_mask(raw: &[u8]) -> std::io::Result<Texels> {
    if raw.len() < 512 * 256 {
        return Err(bad("LV2 layer mask truncated"));
    }
    let mut bgra = Vec::with_capacity(512 * 512 * 4);
    for &b in &raw[..512 * 256] {
        for v in [b & 15, b >> 4] {
            bgra.extend([v * 17; 4]);
        }
    }
    Ok(Texels {
        w: 512,
        h: 512,
        bgra,
    })
}
