//! Procedural sun/moon texture from the installed Xenus assets.
//! XenusTextures.dlv sub_500154D0, original 128x512 "sun" material atlas.
//! The documented luminary state table / transition equations are also used in
//! the project's reverse-engineered Godot implementation (day_night.gd).
use crate::{
    asset::GameRoot,
    texture::{self, Texels},
};
use std::io;

const LUMINARY: [i8; 10] = [2, 0, 2, -1, -1, -2, -3, -2, 1, 1];
const DISK: usize = 128;
const HEIGHT: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LuminaryState {
    /// Original source row in the 128x512 atlas, top-down.
    pub row: f32,
    /// Original overlay strength, already applied to RGB by texture().
    pub brightness: f32,
    /// Sun1.bmp proportion. Moon ignores this.
    pub sun1_mix: f32,
    /// Original MOON00..06 index; None is solar.
    pub moon: Option<u8>,
}

/// Native class transition from previous and next hourly sky presets.
/// Day zero is the first moon phase; phase seven has no visible moon.
pub fn state(minute: u16, a: u8, b: u8, blend: f32, moon_day: u32) -> io::Result<LuminaryState> {
    let bad = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid original sky preset / blend",
        )
    };
    let p = *LUMINARY.get(a as usize).ok_or_else(bad)?;
    let n = *LUMINARY.get(b as usize).ok_or_else(bad)?;
    if !blend.is_finite() {
        return Err(bad());
    }
    let k = blend.clamp(0., 1.);
    let hour = (minute / 60) % 24;
    let mut row = 0.;
    let bright;
    let mut mix = 0.;
    let mut moon = None;

    if p <= -2 && n <= -2 {
        row = if hour == 21 {
            (1. - k) * 384.
        } else if hour == 4 {
            k * 384.
        } else if hour >= 22 || hour < 4 {
            0.
        } else {
            384.
        };
        let phase = moon_day % 14;
        // New-moon phase is absent in original materials.
        if phase == 7 {
            bright = 0.;
        } else {
            moon = Some(if phase < 7 {
                phase as u8
            } else {
                (14 - phase) as u8
            });
            bright = match (p, n) {
                (-3, -2) => k,
                (-2, -3) => 1. - k,
                (-2, -2) => 1.,
                _ => 0.,
            };
        }
    } else {
        row = match (p, n) {
            (-3 | -2, 1) => 384. - k * 128.,
            (1, 0 | 2) => (1. - k) * 256.,
            (0 | 2, -1) => k * 256.,
            (-1, -3 | -2) => 384. - (1. - k) * 128.,
            _ => row,
        };
        bright = if p != 0 {
            if n != 0 {
                1.
            } else if matches!(p, 1 | 2) {
                1. - k
            } else {
                0.
            }
        } else if matches!(n, -1 | 2) {
            k
        } else {
            0.
        };
        mix = if n == 1 {
            1. - k
        } else if n == -1 {
            k
        } else if n < -1 {
            1.
        } else {
            0.
        };
    }
    Ok(LuminaryState {
        row,
        brightness: bright,
        sun1_mix: mix,
        moon,
    })
}

fn disk(game: &GameRoot, filename: &str) -> io::Result<Texels> {
    let t = texture::load(&game.0.join("GameData").join(filename))?;
    if t.w != DISK as u32 || t.h != DISK as u32 || t.bgra.len() != DISK * DISK * 4 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Original sun/moon image is not 128x128 BGRA",
        ));
    }
    Ok(t)
}

/// Rebuild the original additive SUN.MAT texture at a deterministic timeline
/// minute. All nonblack RGB comes exclusively from the installed BMPs.
/// Alpha is 255 throughout; draw with ONE + ONE (or SRCALPHA + ONE).
pub fn texture_with_moon_day(
    game: &GameRoot,
    minute: u16,
    a: u8,
    b: u8,
    blend: f32,
    moon_day: u32,
) -> io::Result<Option<Texels>> {
    let s = state(minute, a, b, blend, moon_day)?;
    if s.brightness <= 0. {
        return Ok(None);
    }
    let (a, b) = if let Some(i) = s.moon {
        (disk(game, &format!("MOON{i:02}.bmp"))?, None)
    } else if s.sun1_mix >= 1. {
        (disk(game, "Sun1.bmp")?, None)
    } else if s.sun1_mix <= 0. {
        (disk(game, "Sun.bmp")?, None)
    } else {
        (disk(game, "Sun.bmp")?, Some(disk(game, "Sun1.bmp")?))
    };
    let mut bgra = vec![0; DISK * HEIGHT * 4];
    for alpha in bgra.iter_mut().skip(3).step_by(4) {
        *alpha = 255;
    }
    let row = s.row.round().clamp(0., (HEIGHT - DISK) as f32) as usize;
    for y in 0..DISK {
        for x in 0..DISK {
            let from = (y * DISK + x) * 4;
            let to = ((row + y) * DISK + x) * 4;
            for c in 0..3 {
                let v0 = a.bgra[from + c] as f32;
                let v = if let Some(other) = &b {
                    v0 * (1. - s.sun1_mix) + other.bgra[from + c] as f32 * s.sun1_mix
                } else {
                    v0
                };
                bgra[to + c] = (v * s.brightness).round().clamp(0., 255.) as u8;
            }
        }
    }
    Ok(Some(Texels {
        w: DISK as u32,
        h: HEIGHT as u32,
        bgra,
    }))
}

pub fn texture(
    game: &GameRoot,
    minute: u16,
    a: u8,
    b: u8,
    blend: f32,
) -> io::Result<Option<Texels>> {
    texture_with_moon_day(game, minute, a, b, blend, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_luminary_transitions() {
        let day = state(13 * 60, 0, 0, 0., 0).unwrap();
        assert_eq!(
            (day.row, day.brightness, day.sun1_mix, day.moon),
            (0., 1., 0., None)
        );
        let dusk = state(19 * 60 + 30, 0, 3, 0.5, 0).unwrap();
        assert_eq!((dusk.row, dusk.brightness, dusk.sun1_mix), (128., 1., 0.5));
        assert_eq!(state(6 * 60 + 30, 5, 8, 0.5, 0).unwrap().row, 320.);
        assert_eq!(state(7 * 60 + 30, 8, 0, 0.5, 0).unwrap().row, 128.);
        assert_eq!(state(20 * 60 + 30, 3, 5, 0.5, 0).unwrap().row, 320.);
        assert_eq!(state(13 * 60, 1, 1, 0., 0).unwrap().brightness, 0.);
        assert_eq!(state(13 * 60, 0, 1, 0.5, 0).unwrap().brightness, 0.5);
        assert!(state(0, 10, 0, 0., 0).is_err());
        assert!(state(0, 0, 0, f32::NAN, 0).is_err());
    }
    #[test]
    fn native_moon_hours_and_phase() {
        let rise = state(21 * 60 + 30, 5, 7, 0.5, 0).unwrap();
        assert_eq!((rise.row, rise.moon, rise.brightness), (192., Some(0), 1.));
        assert_eq!(state(23 * 60, 5, 5, 0., 3).unwrap().moon, Some(3));
        assert_eq!(state(23 * 60, 5, 5, 0., 11).unwrap().moon, Some(3));
        assert_eq!(state(23 * 60, 5, 5, 0., 7).unwrap().brightness, 0.);
        assert_eq!(state(4 * 60 + 30, 5, 6, 0.5, 0).unwrap().row, 192.);
        assert_eq!(state(23 * 60, 6, 6, 0., 0).unwrap().brightness, 0.);
    }
}

/// Original sun direction from the native path endpoints (centimetres, relative to camera).
pub fn sun_direction(minute: u16, a: u8, b: u8, blend: f32) -> Option<([f32; 3], f32)> {
    let s = state(minute, a, b, blend, 0).ok()?;
    if s.moon.is_some() || s.brightness <= 0. {
        return None;
    }
    let row = (s.row + 72.).clamp(0., 440.);
    let k = row / 440.;
    let mut v = [
        279011. * (1. - k) + 427147. * k,
        -535100. * (1. - k) + 220686. * k,
        295756. * (1. - k) + 440552. * k,
    ];
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm < 1e-4 {
        return None;
    }
    for x in &mut v {
        *x /= norm;
    }
    let fade = (1. - (row - 260.).max(0.) / 30.).clamp(0., 1.);
    let strength = s.brightness * fade;
    if strength <= 0.01 {
        return None;
    }
    Some((v, strength))
}
