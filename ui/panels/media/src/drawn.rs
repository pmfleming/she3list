//! Pictures for made-up pieces: a few plain shapes each, worked out here. None of them
//! is a picture of anything that exists.

use kit::picture::Picture;

type Colour = [f32; 3];

/// Each picture is drawn this many times finer, so that its edges are smooth.
const FINE: u32 = 3;

fn hex(colour: u32) -> Colour {
    [16, 8, 0].map(|by| (colour >> by & 255) as f32)
}

fn mix(a: Colour, b: Colour, share: f32) -> Colour {
    std::array::from_fn(|at| a[at] + (b[at] - a[at]) * share.clamp(0., 1.))
}

/// How far a point is from another.
fn far(x: f32, y: f32, to: (f32, f32)) -> f32 {
    f32::hypot(x - to.0, y - to.1)
}

/// Round lamps on strings over a hill at dusk.
fn lanterns(x: f32, y: f32) -> Colour {
    let sky = mix(hex(0x2f3b57), hex(0xb98f86), y * 1.1);
    let lamps = [
        (0.2, 0.34, 0.1),
        (0.47, 0.46, 0.13),
        (0.77, 0.3, 0.09),
        (0.68, 0.68, 0.06),
        (0.24, 0.66, 0.05),
    ];
    for (at, down, wide) in lamps {
        let away = far(x, y * 0.85, (at, down * 0.85)) / wide;
        if away < 1. {
            return mix(hex(0xf0d9a6), hex(0xcf8f62), away * away);
        }
        if (x - at).abs() < 0.003 && y < down {
            return hex(0x1f2638);
        }
    }
    let hill = 0.84 + 0.05 * (x * 7.).sin();
    if y > hill { hex(0x232c3f) } else { sky }
}

/// A road that runs to the edge of a plain.
fn road(x: f32, y: f32) -> Colour {
    if y < 0.46 {
        return mix(hex(0x9db0b8), hex(0xd8cfc0), y * 2.);
    }
    let down = (y - 0.46) / 0.54;
    let wide = 0.02 + 0.4 * down;
    let aside = (x - 0.5 - 0.08 * (1. - down)).abs();
    if aside < 0.012 * (1. + 3. * down) && (down * down * 18.).fract() < 0.55 {
        hex(0xd9d0b4)
    } else if aside < wide {
        hex(0x4a4f5a)
    } else {
        mix(hex(0x8b9477), hex(0x59644f), down)
    }
}

/// A small boat on long waves.
fn ferry(x: f32, y: f32) -> Colour {
    if far(x, y, (0.7, 0.27)) < 0.11 {
        return hex(0xe8cfa0);
    }
    let hull = y > 0.5 && y < 0.6 && (x - 0.42).abs() < 0.23 - (y - 0.5) * 0.7;
    let house = y > 0.4 && y <= 0.5 && (x - 0.4).abs() < 0.1;
    if hull {
        return hex(0x7a4f4a);
    }
    if house {
        return hex(0xdcd6c8);
    }
    let wave = |at: f32, by: f32| y > at + 0.012 * (x * 25. + by).sin();
    if wave(0.86, 4.) {
        hex(0x2e4a55)
    } else if wave(0.72, 2.) {
        hex(0x3d5f6a)
    } else if wave(0.585, 0.) {
        hex(0x567d84)
    } else {
        mix(hex(0x8fa5ad), hex(0xc9b8a2), y * 1.6)
    }
}

/// A cross of four vanes in front of slanted fields.
fn vane(x: f32, y: f32) -> Colour {
    let (dx, dy) = (x - 0.5, y - 0.42);
    let (a, b) = ((dx + dy) * 0.707, (dx - dy) * 0.707);
    let blade = |long: f32, thick: f32| long.abs() < 0.3 && thick * long.signum() > 0.;
    if far(x, y, (0.5, 0.42)) < 0.035 {
        return hex(0x33333f);
    }
    if (blade(a, b) && b.abs() < 0.09) || (blade(b, -a) && a.abs() < 0.09) {
        return hex(0xc7b6cf);
    }
    if dy > 0. && dx.abs() < 0.02 + dy * 0.09 {
        return hex(0x5a5266);
    }
    let field = ((x * 0.6 + y) * 7.).floor() as i32 % 2 == 0;
    if y > 0.74 {
        hex(if field { 0x7c8a68 } else { 0x6a7859 })
    } else {
        mix(hex(0x4c5570), hex(0xa796a8), y * 1.3)
    }
}

/// Bars of a gate, and what is behind it.
fn gate(x: f32, y: f32) -> Colour {
    let post = !(0.09..=0.91).contains(&x) && y > 0.2;
    let bar = (y - 0.3).rem_euclid(0.15) < 0.05 && y > 0.3 && y < 0.88;
    let brace = (y - 0.32 - (x - 0.1) * 0.62).abs() < 0.035;
    if post {
        hex(0x4b4038)
    } else if bar || (brace && y < 0.85) {
        hex(0xb59f7f)
    } else if y > 0.62 + 0.03 * (x * 9.).sin() {
        hex(0x61755b)
    } else {
        mix(hex(0x7d97a8), hex(0xc4cdc9), y * 1.5)
    }
}

/// Still water between two banks, and lamps along it.
fn canal(x: f32, y: f32) -> Colour {
    let bank = 0.52;
    let lamp = (x * 6.).fract() - 0.5;
    let up = if y < bank { y } else { 2. * bank - y };
    let dim = if y < bank { 1. } else { 0.6 };
    let glow = 1. - far(lamp / 6. * 1.78, up, (0., 0.36)) / 0.09;
    let back = if up > 0.42 {
        hex(0x28303c)
    } else {
        mix(hex(0x1d2636), hex(0x55607a), up * 2.)
    };
    if lamp.abs() < 0.02 && up > 0.36 {
        return mix(hex(0x141a24), back, 0.3);
    }
    mix(back, hex(0xe9c98d), glow.max(0.) * dim)
}

/// Draws one of them.
fn draw(size: (u32, u32), colour: fn(f32, f32) -> Colour) -> Option<Picture> {
    let (width, height) = size;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0.; 3];
            for part in 0..FINE * FINE {
                let across = x as f32 + (part % FINE) as f32 / FINE as f32;
                let down = y as f32 + (part / FINE) as f32 / FINE as f32;
                let here = colour(across / width as f32, down / height as f32);
                sum = std::array::from_fn(|at| sum[at] + here[at]);
            }
            let mean = sum.map(|it| (it / (FINE * FINE) as f32) as u8);
            pixels.extend([mean[0], mean[1], mean[2], 255]);
        }
    }
    Picture::new(width, height, pixels)
}

/// The picture with this name.
pub fn picture(name: &str) -> Option<Picture> {
    let (square, film) = ((300, 300), (480, 270));
    match name {
        "lanterns" => draw(square, lanterns),
        "road" => draw(square, road),
        "ferry" => draw(square, ferry),
        "vane" => draw(square, vane),
        "gate" => draw(film, gate),
        "canal" => draw(film, canal),
        _ => None,
    }
}
