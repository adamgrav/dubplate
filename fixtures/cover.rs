//! Tidal Studies. Deterministic RGB artwork for the synthetic recordings.
use std::io::{self, Write};
// Draw the lettering into the master itself. Each letter is a small geometric
// stencil so the same cover can be regenerated without a font installation.
fn ink(mut x: f64, y: f64) -> bool {
    let (word, y): (&[u8], f64) = if y < 114. {
        (b"TIDAL", y - 57.)
    } else {
        (b"STUDIES", y - 126.)
    };
    x -= 42.;
    if !(0.0..56.).contains(&y) || x < 0. {
        return false;
    }
    for &letter in word {
        let width = match letter {
            b'I' => 11.,
            b'A' => 52.,
            b'L' => 36.,
            b'E' => 38.,
            _ => 44.,
        };
        if x >= width {
            x -= width + 5.;
            continue;
        }
        if x < 0. {
            return false;
        }
        let arc = |dx: f64, dy: f64, r: f64| (r - 11.0..r).contains(&dx.hypot(dy));
        return match letter {
            b'T' => y < 10. || (16.5..27.5).contains(&x),
            b'I' => true,
            b'D' => {
                if x <= 16. {
                    x < 11. || !(10.5..45.5).contains(&y)
                } else {
                    arc(x - 16., y - 28., 28.)
                }
            }
            b'A' => {
                let dx = (x - 26.).abs();
                dx < 7.5 + 0.33 * y && (dx > 0.33 * y - 4. || (34.0..44.).contains(&y))
            }
            b'L' => x < 11. || y >= 46.,
            b'E' => x < 11. || !(10.0..46.).contains(&y) || (23.0..33.).contains(&y) && x < 34.,
            b'U' => {
                if y < 34. {
                    x < 11. || x >= 33.
                } else {
                    arc(x - 22., y - 34., 22.)
                }
            }
            b'S' => {
                if x < 16.75 {
                    arc(x - 16.75, y - 16.75, 16.75)
                        || y >= 39.25 && arc(x - 16.75, y - 39.25, 16.75)
                } else if x >= 27.25 {
                    arc(x - 27.25, y - 39.25, 16.75)
                        || y < 16.75 && arc(x - 27.25, y - 16.75, 16.75)
                } else {
                    y < 11. || (22.5..33.5).contains(&y) || y >= 45.
                }
            }
            _ => false,
        };
    }
    false
}

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut seed = 504u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f64 / 4294967296. - 0.5
    };
    let levels = [
        [154., 171., 147.],
        [94., 146., 143.],
        [41., 106., 114.],
        [20., 73., 85.],
        [12., 54., 65.],
        [11., 38., 47.],
    ];
    let mut noise = vec![[0.; 6]; 640];
    for x in 1..640 {
        for i in 0..6 {
            noise[x][i] = 0.975 * noise[x - 1][i] + rand() * 4.;
        }
    }
    for y in 0..640 {
        let y = y as f64;
        let shift = rand() * 11.;
        for (x, n) in noise.iter().enumerate() {
            let x = x as f64;
            let sun = (x - 414.).hypot(y - 234.) < 172.;
            let mut color = if sun {
                [249., 89., 44.]
            } else {
                [244., 226., 186.]
            };
            for (i, &ink) in levels.iter().enumerate() {
                let k = i as f64;
                let top = 320.
                    + k * 52.
                    + n[i]
                    + 47. * (x / 135. + k * 1.6).sin()
                    + 9. * (x / 30. + k * 3.).cos()
                    + 4. * (x / 11. + k * 2.).sin();
                if y >= top {
                    color = ink
                }
            }
            if y > 340.
                && y < 490.
                && ((y + shift * 0.25) % 4.) < 1.
                && (x - 414. + shift * 7.).abs() < 85. - (y - 340.) * 0.38 + rand() * 12.
            {
                color = [252., 165., 85.];
            }
            if x < 360. && y < 183. {
                let mut coverage = 0.;
                for dx in [0.25, 0.75] {
                    for dy in [0.25, 0.75] {
                        if ink(x + dx, y + dy) {
                            coverage += 0.25;
                        }
                    }
                }
                for (v, ink) in color.iter_mut().zip([16., 44., 49.]) {
                    *v += coverage * (ink - *v);
                }
            }
            let grain = (rand() + rand()) * 27.;
            let rgb = color.map(|v| (v + grain) as u8);
            out.write_all(&rgb)?;
        }
    }
    Ok(())
}
