//! Breakwater surfaces. Rune repeats a single 192 pt tile behind the controls.
//! Opaque input fills keep grain out of text, even during inline editing.
use super::{Color, El, c};
use rune::Pixels;
use std::sync::{LazyLock, OnceLock};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub dark: bool,
    pub paper: Color,
    pub panel: Color,
    pub control: Color,
    pub field: Color,
    pub ink: Color,
    pub muted: Color,
    pub line: Color,
    pub hover: Color,
    pub brand: Color,
    pub accent: Color,
    pub accent_text: Color,
    pub focus: Color,
    pub warning: Color,
    pub dirty: Color,
    pub inverse: Color,
    pub selected: Color,
    pub sub: Color,
}

impl Palette {
    pub(super) fn new(dark: bool) -> Self {
        let pair = |a, b| if dark { c(b) } else { c(a) };
        Self {
            dark,
            paper: c(Paper.rgb(dark)),
            panel: c(Panel.rgb(dark)),
            control: pair(0xfaf3df, 0x193a3e),
            field: pair(0xfff9e9, 0x183b40),
            ink: pair(0x0c3339, 0xfff2d6),
            muted: pair(0x53655c, 0xa9c2b9),
            line: pair(0xc9c5af, 0x345054),
            hover: pair(0xdee2c9, 0x24494d),
            brand: pair(0xfa5128, 0xff714b),
            accent: pair(0xf95025, 0xff714b),
            accent_text: pair(0xb13716, 0xff8964),
            focus: pair(0xb63712, 0xff9a70),
            warning: pair(0x9b2c1c, 0xff9989),
            dirty: pair(0xc23a12, 0xff855b),
            inverse: pair(0xfff1ce, 0x103339),
            selected: pair(0x11454a, 0xf3e2be),
            sub: pair(0xefe9d4, 0x14373b),
        }
    }

    /// The file tree and transport always use light controls on dark teal.
    pub(super) fn ocean(self) -> Self {
        Self {
            dark: self.dark,
            ink: c(0xfff1d2),
            muted: c(0xb0c9bd),
            line: if self.dark { c(0x395052) } else { c(0x405e5b) },
            hover: if self.dark { c(0x1e3d40) } else { c(0x234d4e) },
            control: if self.dark { c(0x18373b) } else { c(0x21494c) },
            accent_text: c(0xff9870),
            ..Self::new(true)
        }
    }

    pub(super) fn stripe(self, index: usize) -> Color {
        if index % 2 == 1 {
            c(0x82977b).alpha(if self.dark { 0.065 } else { 0.055 })
        } else {
            Color::TRANSPARENT
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Surface {
    Paper,
    Panel,
    Browser,
    Player,
}
pub(super) use Surface::*;

impl Surface {
    fn rgb(self, dark: bool) -> u32 {
        let (light, night) = match self {
            Paper => (0xfbf4df, 0x0e3036),
            Panel => (0xf3e9cf, 0x0a272d),
            Browser => (0x103c40, 0x09242a),
            Player => (0x092e34, 0x061e24),
        };
        if dark { night } else { light }
    }

    fn tile(self, dark: bool) -> &'static Pixels {
        static GRAIN: LazyLock<image::GrayImage> = LazyLock::new(|| {
            image::load_from_memory_with_format(
                include_bytes!("grain.png"),
                image::ImageFormat::Png,
            )
            .expect("bundled paper texture")
            .into_luma8()
        });
        static TILES: [[OnceLock<Pixels>; 2]; 4] = [const { [const { OnceLock::new() }; 2] }; 4];
        TILES[self as usize][usize::from(dark)].get_or_init(|| {
            // Light paper uses multiply. Every channel of each dark base
            // is below mid-grey, so overlay reduces to 2 * base * grain.
            let multiply = !dark && matches!(self, Paper | Panel);
            let strength = if multiply {
                0.055
            } else if matches!(self, Paper) {
                0.0335
            } else {
                0.108
            };
            let [_, r, g, b] = self.rgb(dark).to_be_bytes();
            let rgba = GRAIN
                .as_raw()
                .iter()
                .flat_map(|&v| {
                    let noise = f32::from(v) / 255.;
                    let weight = if multiply { noise } else { 2. * noise };
                    let tint = |channel| {
                        (f32::from(channel) * (1. + strength * (weight - 1.))).round() as u8
                    };
                    [tint(r), tint(g), tint(b), 255]
                })
                .collect();
            Pixels::from_rgba(GRAIN.width(), GRAIN.height(), rgba)
        })
    }
}

pub(super) trait Textured {
    fn grain(self, surface: Surface, p: Palette) -> Self;
}
impl Textured for El {
    fn grain(self, surface: Surface, p: Palette) -> Self {
        // A texture is decorative. Keep the child controls in the accessibility
        // tree without giving the container Rune's implicit image role.
        self.role("presentation")
            .fill(c(surface.rgb(p.dark)))
            .pixels_tile(surface.tile(p.dark), [192., 192.])
    }
}
