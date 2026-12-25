//! Material selection derived from the native MAT flags and PSH formulas.
use std::collections::HashMap;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Opaque,
    Alpha,
    Add,
    Multiply,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    #[default]
    Plain,
    Env,
    Glass,
    AlphaGlow,
    Glow,
    HighTiled,
    Bump,
    Landswell,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fx {
    pub surface: Surface,
    pub blend: Blend,
    pub alpha_test: bool,
    pub high_contrast: bool,
    pub alpha_power: f32,
    pub uv_scroll: [f32; 2],
    pub secondary_scale: [f32; 2],
    pub reflection: f32,
    pub water_bump: [f32; 2],
    pub bump: [f32; 2],
    pub swell: [[f32; 5]; 3],
    pub glow_rgb: [f32; 3],
    pub glow_day: f32,
    pub glow_night: f32,
    pub wrap: [bool; 2],
}
impl Default for Fx {
    fn default() -> Self {
        Self {
            surface: Surface::Plain,
            blend: Blend::Opaque,
            alpha_test: false,
            high_contrast: false,
            alpha_power: 0.,
            uv_scroll: [0.; 2],
            secondary_scale: [1.; 2],
            reflection: 1.,
            water_bump: [0.04, 0.06],
            bump: [0., 0.],
            swell: [
                [0.5, 0.1, 0., 0.35, 0.05],
                [0.5, 0.1, 2.1, 0.35, 0.02],
                [0.5, 0.1, 4.2, 0.35, 0.04],
            ],
            glow_rgb: [1.; 3],
            glow_day: 0.,
            glow_night: 1.,
            wrap: [true; 2],
        }
    }
}
fn yes(m: &HashMap<String, String>, name: &str) -> bool {
    m.get(name)
        .is_some_and(|s| matches!(s.to_ascii_uppercase().as_str(), "YES" | "1" | "TRUE"))
}
fn num(m: &HashMap<String, String>, name: &str, default: f32) -> f32 {
    m.get(name)
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}
fn uv_effect(m: &HashMap<String, String>, n: usize, effect: &str, default: [f32; 2]) -> [f32; 2] {
    let key = format!("UVEFFECT{n}");
    let Some(s) = m.get(&key) else { return default };
    let a: Vec<_> = s.split_whitespace().collect();
    if a.len() != 3 || !a[0].eq_ignore_ascii_case(effect) {
        return default;
    }
    std::array::from_fn(|i| {
        a[i + 1]
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .unwrap_or(default[i])
    })
}
impl Fx {
    pub fn parse(m: &HashMap<String, String>, code: u8, layer: usize) -> Self {
        let ty = m
            .get("TYPE")
            .map(|s| s.to_ascii_uppercase())
            .unwrap_or_default();
        let blending = m
            .get("BLENDING")
            .map(|s| s.to_ascii_uppercase())
            .unwrap_or_default();
        let overlay = matches!(ty.as_str(), "LAYERED" | "TERRAIN") && code > 0;
        let blend = if overlay {
            Blend::Alpha
        } else if ty == "WATER" {
            Blend::Alpha
        } else if ty == "ALPHAKEY" || ty == "HIGHTILED" {
            Blend::Opaque
        } else {
            match blending.as_str() {
                "ALPHABLEND" => Blend::Alpha,
                "OVERLAY" => Blend::Add,
                "MULTIPLY" => Blend::Multiply,
                _ => {
                    // Native DX8RENDER material parser (dec_matparse, label 284):
                    // both TRANSPARENT types default to ALPHABLEND when BLENDING is absent.
                    // ALPHAKEY is the distinct cutout type. TRANSPARENT: No is *not*
                    // an override of the native transparent shader class.
                    if yes(m, "TRANSLUCENT")
                        || matches!(ty.as_str(), "TRANSPARENT" | "TRANSPARENT_ENVMAP")
                    {
                        Blend::Alpha
                    } else {
                        Blend::Opaque
                    }
                }
            }
        };
        let alpha_test = ty != "WATER"
            && (ty == "ALPHAKEY" || (blend == Blend::Opaque && yes(m, "TRANSPARENT")));
        let surface = match ty.as_str() {
            "ENVMAP" => Surface::Env,
            "TRANSPARENT_ENVMAP" => Surface::Glass,
            "ALPHAGLOW" => Surface::AlphaGlow,
            "GLOWCOLOR" => Surface::Glow,
            "HIGHTILED" => Surface::HighTiled,
            "BUMPMAP" => Surface::Bump,
            "LANDSWELL" => Surface::Landswell,
            "TERRAIN"
                if m.get(&format!("TEXTURE{layer}_BUMP"))
                    .is_some_and(|s| !s.eq_ignore_ascii_case("NONE")) =>
            {
                Surface::Bump
            }
            _ => Surface::Plain,
        };
        let high_contrast = ty == "LAYERED" && overlay && yes(m, "HIGHCONTRAST");
        let has_alpha = ty == "LAYERED" && overlay && yes(m, &format!("TEXTURE{layer}_HASALPHA"));
        let alpha_power = if has_alpha {
            if high_contrast {
                3.
            } else {
                2.
            }
        } else {
            0.
        };
        Self {
            surface,
            blend,
            alpha_test,
            high_contrast,
            alpha_power,
            uv_scroll: uv_effect(m, layer, "SCROLL", [0.; 2]),
            secondary_scale: uv_effect(m, 2, "SCALE", [1.; 2]),
            reflection: (num(m, "REFLECTIONOPACITY", 255.) / 255.).clamp(0., 1.),
            water_bump: [
                num(m, "BUMPINESS1", 0.04).clamp(0., 1.),
                num(m, "BUMPINESS2", 0.06).clamp(0., 1.),
            ],
            bump: [
                num(
                    m,
                    &format!("TEXTURE{layer}_BUMPINESS"),
                    num(m, "BUMPINESS", 0.5),
                )
                .clamp(0., 1.),
                num(
                    m,
                    &format!("TEXTURE{layer}_SPECULARSTRENGTH"),
                    num(m, "SPECULARSTRENGTH", 0.),
                )
                .clamp(0., 4.),
            ],
            swell: std::array::from_fn(|i| {
                let default = Fx::default().swell[i];
                let key = format!("UVEFFECT{}", i + 1);
                let Some(v) = m.get(&key) else { return default };
                let parts: Vec<_> = v.split_whitespace().collect();
                if parts.len() != 6 || !parts[0].eq_ignore_ascii_case("LANDSWELL") {
                    return default;
                }
                std::array::from_fn(|k| {
                    parts[k + 1]
                        .parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .unwrap_or(default[k])
                })
            }),
            glow_rgb: [
                num(m, "GLOWCOLOR_R", 255.),
                num(m, "GLOWCOLOR_G", 255.),
                num(m, "GLOWCOLOR_B", 255.),
            ]
            .map(|v| v.clamp(0., 255.) / 255.),
            glow_day: num(m, "DAYGLOW", 0.).max(0.),
            glow_night: num(m, "NIGHTGLOW", 1.).max(0.),
            wrap: ["UTILING", "VTILING"]
                .map(|key| !m.get(key).is_some_and(|s| s.eq_ignore_ascii_case("NO"))),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn mat(s: &str) -> HashMap<String, String> {
        s.lines()
            .filter_map(|l| l.split_once(':'))
            .map(|(a, b)| (a.trim().to_ascii_uppercase(), b.trim().to_string()))
            .collect()
    }
    #[test]
    fn original_blending_and_cutouts() {
        assert_eq!(
            Fx::parse(&mat("Type: Transparent\nBLENDING: MULTIPLY"), 0, 1).blend,
            Blend::Multiply
        );
        assert_eq!(
            Fx::parse(&mat("Type: Transparent\nBLENDING: OVERLAY"), 0, 1).blend,
            Blend::Add
        );
        let rotor = Fx::parse(
            &mat("Type: Transparent\nTRANSPARENT: No\nTexture1_Opacity: 205\nTWOSIDED: YES"),
            0,
            1,
        );
        assert!(!rotor.alpha_test);
        assert_eq!(rotor.blend, Blend::Alpha);
        let cut = Fx::parse(&mat("Type: AlphaKey\nTRANSPARENT: No"), 0, 1);
        assert!(cut.alpha_test);
        assert_eq!(cut.blend, Blend::Opaque);
        let glass = Fx::parse(
            &mat("Type: TRANSPARENT_ENVMAP\nBLENDING: ALPHABLEND\nREFLECTIONOPACITY: 150"),
            0,
            1,
        );
        assert_eq!(glass.surface, Surface::Glass);
        assert!(!glass.alpha_test);
        assert!((glass.reflection - 150. / 255.).abs() < 1e-6);
    }
    #[test]
    #[ignore = "requires installed original Xenus SDK/retail MAT assets"]
    fn sdk_rotor_and_foliage_have_distinct_native_alpha_modes() {
        let root = crate::asset::GameRoot::detect().unwrap();
        let ix = crate::model::ActorModel::material_index(&root);
        let rotor = crate::world::material(&root, &ix, "STS_CH146_ROTATION_SURFACE", 0, 0);
        let leaves = crate::world::material(&root, &ix, "KIR_GREENERY", 0, 0);
        assert!(rotor.texture.is_some() && leaves.texture.is_some());
        assert_eq!(rotor.fx.blend, Blend::Alpha);
        assert!(!rotor.transparent && rotor.translucent);
        assert_eq!(leaves.fx.blend, Blend::Opaque);
        assert!(leaves.transparent && !leaves.translucent);
    }
    #[test]
    fn original_layer_flags_and_glow() {
        let l = Fx::parse(
            &mat("Type: LAYERED\nHIGHCONTRAST: YES\nTEXTURE3_HASALPHA: YES"),
            2,
            3,
        );
        assert!(l.high_contrast);
        assert_eq!(l.alpha_power, 3.);
        assert_eq!(l.blend, Blend::Alpha);
        let f = Fx::parse(
            &mat("Type: GlowColor\nNIGHTGLOW: 1.3\nDAYGLOW: 0\nGLOWCOLOR_G: 253"),
            0,
            1,
        );
        assert_eq!(f.surface, Surface::Glow);
        assert_eq!(f.glow_night, 1.3);
        assert_eq!(f.glow_rgb[1], 253. / 255.);
    }
}
