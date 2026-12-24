use crate::{asset::GameRoot, texture};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Seek, SeekFrom};

/// Scene-level weather controls. Old project files get the clear original 13:00 sky.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Environment {
    pub minute: u16,
    pub sky: Option<u8>,
    pub weather: u8,
    pub rain: u8,
    pub fog: u8,
    pub fog_start: f32,
    pub fog_end: f32,
}
impl Default for Environment {
    fn default() -> Self {
        Self {
            minute: 13 * 60,
            sky: None,
            weather: 0,
            rain: 0,
            fog: 0,
            fog_start: 30.,
            fog_end: 595.,
        }
    }
}
impl Environment {
    pub fn clean(mut self) -> Self {
        self.minute = self.minute.min(1439);
        self.sky = self.sky.filter(|i| *i < 10);
        self.weather = self.weather.min(2);
        self.rain = self.rain.min(3);
        self.fog = self.fog.min(2);
        if !self.fog_start.is_finite()
            || !self.fog_end.is_finite()
            || self.fog_start < 0.
            || self.fog_end <= self.fog_start
            || self.fog_end > 100000.
        {
            self.fog_start = 30.;
            self.fog_end = 595.;
        }
        self
    }
    pub fn clock(&self) -> String {
        format!("{:02}:{:02}", self.minute / 60, self.minute % 60)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atmosphere {
    pub sky_a: u8,
    pub sky_b: u8,
    pub blend: f32,
    pub day: [f32; 3],
    pub night: [f32; 3],
    pub fog_rgb: [f32; 3],
    pub fog_enabled: bool,
    pub fog_start: f32,
    pub fog_end: f32,
    pub rain: f32,
}
impl Default for Atmosphere {
    fn default() -> Self {
        Self {
            sky_a: 0,
            sky_b: 0,
            blend: 0.,
            day: [1.; 3],
            night: [0.; 3],
            fog_rgb: [108. / 255., 146. / 255., 184. / 255.],
            fog_enabled: true,
            fog_start: 30.,
            fog_end: 595.,
            rain: 0.,
        }
    }
}
pub fn rgb_argb(c: [f32; 3]) -> u32 {
    0xff000000
        | ((c[0].clamp(0., 1.) * 255.).round() as u32) << 16
        | ((c[1].clamp(0., 1.) * 255.).round() as u32) << 8
        | (c[2].clamp(0., 1.) * 255.).round() as u32
}
fn rgb(b: &[u8]) -> [f32; 3] {
    [b[2] as f32 / 255., b[1] as f32 / 255., b[0] as f32 / 255.]
}
#[derive(Clone, Copy, Debug)]
struct Preset {
    day: [f32; 3],
    night: [f32; 3],
    fog_rgb: [f32; 3],
}
pub struct NativeEnvironment {
    presets: [Preset; 10],
}
fn fog_color(path: &std::path::Path) -> io::Result<[f32; 3]> {
    // First stored BMP pixel, not the top-left display pixel: native bottom-left horizon fog.
    let mut f = std::fs::File::open(path)?;
    let mut header = [0u8; 54];
    f.read_exact(&mut header)?;
    if &header[..2] != b"BM" || u16::from_le_bytes([header[28], header[29]]) != 24 {
        return Err(io::Error::other("Original sky BMP must be 24-bit"));
    }
    let off = u32::from_le_bytes(header[10..14].try_into().unwrap());
    f.seek(SeekFrom::Start(off as u64))?;
    let mut pixel = [0u8; 3];
    f.read_exact(&mut pixel)?;
    Ok(rgb(&pixel))
}
impl NativeEnvironment {
    pub fn load(game: &GameRoot) -> io::Result<Self> {
        let colors = texture::load(&game.0.join("GameData/colorModulate.bmp"))?;
        if colors.w < 10 || colors.h < 16 {
            return Err(io::Error::other(
                "Original colorModulate.bmp must contain ten day/night columns",
            ));
        }
        let mut presets = [Preset {
            day: [0.; 3],
            night: [0.; 3],
            fog_rgb: [0.; 3],
        }; 10];
        for i in 0..10 {
            let at = |y: usize| rgb(&colors.bgra[(y * colors.w as usize + i) * 4..][..4]);
            presets[i] = Preset {
                day: at(0),
                night: at(8),
                fog_rgb: fog_color(&game.0.join(format!("TEXTURES/SKY/Sky{i:02}.bmp")))?,
            };
        }
        Ok(Self { presets })
    }
    pub fn resolve(&self, e: Environment) -> Atmosphere {
        let e = e.clean();
        let hour = e.minute / 60;
        let variant = e.weather;
        // Exact hour families from native Sky.txt and sub_5901C780.
        // Instead of original RNG, the editor uses a fixed selected weather variant.
        let pick = |h: u16| -> u8 {
            match h % 24 {
                6 => 8 + u8::from(variant != 0),
                7..=18 => variant,
                19 => 3 + u8::from(variant != 0),
                _ => 5 + variant,
            }
        };
        let (a, b, t) = if let Some(s) = e.sky {
            (s, s, 0.)
        } else {
            (
                pick(hour),
                pick((hour + 1) % 24),
                (e.minute % 60) as f32 / 60.,
            )
        };
        let pa = self.presets[a as usize];
        let pb = self.presets[b as usize];
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let mix3 = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|i| mix(a[i], b[i]));
        let wet = |i: u8| if matches!(i, 1 | 6) { 1. } else { 0. };
        let rainy = mix(wet(a), wet(b));
        let (start, end) = if e.fog == 2 {
            (e.fog_start, e.fog_end)
        } else {
            (30. - 20. * rainy, 595. - 400. * rainy)
        };
        Atmosphere {
            sky_a: a,
            sky_b: b,
            blend: t,
            day: mix3(pa.day, pb.day),
            night: mix3(pa.night, pb.night),
            fog_rgb: mix3(pa.fog_rgb, pb.fog_rgb),
            fog_enabled: e.fog != 1,
            fog_start: start,
            fog_end: end,
            rain: match e.rain {
                0 => rainy,
                1 => 0.,
                2 => 0.35,
                _ => 1.,
            },
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authentic_sky_data_from_installed_game() {
        let Ok(game) = GameRoot::detect() else { return };
        let bank = NativeEnvironment::load(&game).unwrap();
        let day = bank.resolve(Environment::default());
        assert_eq!(day.day, [1.; 3]);
        assert_eq!(day.night, [0.; 3]);
        assert_eq!(rgb_argb(day.fog_rgb), 0xff6c92b8);
        let wet = bank.resolve(Environment {
            sky: Some(1),
            ..Default::default()
        });
        assert_eq!((wet.fog_start, wet.fog_end, wet.rain), (10., 195., 1.));
        let night = bank.resolve(Environment {
            minute: 23 * 60,
            ..Default::default()
        });
        assert_eq!(night.sky_a, 5);
        assert_eq!(night.day, [0.; 3]);
        assert!(night.night[2] > 0.9);
        let dusk = bank.resolve(Environment {
            minute: 19 * 60 + 30,
            ..Default::default()
        });
        assert_eq!((dusk.sky_a, dusk.sky_b, dusk.blend), (3, 5, 0.5));
        for i in 0..10 {
            let f = bank.resolve(Environment {
                sky: Some(i),
                ..Default::default()
            });
            assert_eq!((f.sky_a, f.sky_b), (i, i));
        }
    }
}
