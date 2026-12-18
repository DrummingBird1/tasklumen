//! Draws an icon for a program that does not exist: a round tile with a simple sign. The same name
//! always gives the same picture.

use super::noise::Noise;
use crate::model::Icon;

const COLOURS: [[u8; 3]; 12] = [
    [0x2F, 0x6F, 0xDE],
    [0x12, 0x8C, 0x7E],
    [0xC2, 0x4D, 0x2C],
    [0x7A, 0x4F, 0xC9],
    [0xB8, 0x86, 0x0B],
    [0x1F, 0x7A, 0x3D],
    [0xB0, 0x2E, 0x6A],
    [0x3C, 0x5A, 0x7D],
    [0x8A, 0x5A, 0x2B],
    [0x0B, 0x7F, 0xA6],
    [0xA3, 0x35, 0x35],
    [0x55, 0x6B, 0x1F],
];

/// What the parts of Windows look like.
const PLAIN: [u8; 3] = [0x5B, 0x67, 0x75];

/// Bigger pictures are not needed anywhere.
const LARGEST: u16 = 256;

pub(super) fn icon(name: &str, part_of_windows: bool, size: u16) -> Icon {
    let size = size.clamp(1, LARGEST);
    let noise = Noise::new(0x1C0).named(name);
    let (colour, sign) = if part_of_windows {
        (PLAIN, 0)
    } else {
        (
            COLOURS[noise.number(0) as usize % COLOURS.len()],
            1 + noise.number(1) % 7,
        )
    };
    // The length of one pixel, if the tile goes from -1 to 1.
    let pixel = 2.0 / f32::from(size);
    let place = |step: u16| (f32::from(step) + 0.5) * pixel - 1.0;
    let mut pixels = Vec::with_capacity(usize::from(size) * usize::from(size) * 4);
    for y in (0..size).map(place) {
        for x in (0..size).map(place) {
            // How much of the pixel lies inside, from the distance to the edge.
            let inside = |distance: f32| (0.5 - distance / pixel).clamp(0.0, 1.0);
            let tile = inside(tile(x, y));
            let sign = inside(distance(sign, x, y)) * tile;
            for channel in colour {
                // A little lighter at the top.
                let ground = f32::from(channel) * (1.08 - 0.12 * (y + 1.0) / 2.0);
                let shade = ground + (250.0 - ground) * sign;
                pixels.push(shade.clamp(0.0, 255.0) as u8);
            }
            pixels.push((tile * 255.0) as u8);
        }
    }
    Icon {
        size,
        pixels: pixels.into(),
    }
}

fn long(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

/// The distance to a box with round corners; inside it is negative.
fn round_box(x: f32, y: f32, half: (f32, f32), corner: f32) -> f32 {
    let (x, y) = (x.abs() - half.0 + corner, y.abs() - half.1 + corner);
    long(x.max(0.0), y.max(0.0)) + x.max(y).min(0.0) - corner
}

fn tile(x: f32, y: f32) -> f32 {
    round_box(x, y, (0.92, 0.92), 0.42)
}

/// The distance to the edge of a sign; inside it is negative.
fn distance(sign: u64, x: f32, y: f32) -> f32 {
    match sign {
        // A ring.
        0 | 1 => (long(x, y) - 0.4).abs() - 0.11,
        // Three lines of text.
        2 => [-0.34, 0.0, 0.34]
            .map(|line| round_box(x, y - line, (0.46, 0.08), 0.08))
            .into_iter()
            .fold(f32::MAX, f32::min),
        // A triangle that points to the right.
        3 => (x * 0.866 + y.abs() * 0.5 - 0.24).max(-x - 0.36),
        // Bars of different height.
        4 => [(-0.36, 0.22), (0.0, 0.46), (0.36, 0.34)]
            .map(|(bar, high)| round_box(x - bar, y, (0.1, high), 0.1))
            .into_iter()
            .fold(f32::MAX, f32::min),
        // A square that stands on its corner.
        5 => (x.abs() + y.abs() - 0.56) * 0.707,
        // A leaf: where two circles overlap.
        6 => (long(x - 0.34, y) - 0.62).max(long(x + 0.34, y) - 0.62),
        // Two dots and a line between them.
        _ => {
            let dots = (long(x + 0.34, y - 0.2) - 0.2).min(long(x - 0.34, y + 0.2) - 0.2);
            // The way along the line, turned so that it lies flat.
            let (along, across) = (x * 0.862 - y * 0.507, x * 0.507 + y * 0.862);
            dots.min(round_box(along, across, (0.38, 0.07), 0.07))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(icon: &Icon, x: u16, y: u16) -> [u8; 4] {
        let place = (usize::from(y) * usize::from(icon.size) + usize::from(x)) * 4;
        icon.pixels[place..place + 4]
            .try_into()
            .expect("four channels")
    }

    #[test]
    fn it_has_the_size_that_was_asked_for() {
        for size in [1, 16, 20, 48, 256] {
            let icon = icon("Harbor Sync", false, size);
            assert_eq!(icon.size, size);
            assert_eq!(icon.pixels.len(), usize::from(size) * usize::from(size) * 4);
        }
        // Nobody can make it fill the memory.
        assert_eq!(icon("Harbor Sync", false, u16::MAX).size, LARGEST);
        assert_eq!(icon("Harbor Sync", false, 0).size, 1);
    }

    #[test]
    fn a_round_tile_with_a_sign_in_it() {
        for name in crate::sim::catalog::APPS.iter().map(|app| app.name) {
            let icon = icon(name, false, 48);
            assert_eq!(at(&icon, 0, 0)[3], 0, "{name}: the corner is clear");
            assert_eq!(at(&icon, 24, 3)[3], 255, "{name}: the tile is not");
            let light = icon
                .pixels
                .chunks(4)
                .filter(|pixel| pixel[3] == 255 && pixel[0] > 240);
            let light = light
                .filter(|pixel| pixel[1] > 240 && pixel[2] > 240)
                .count();
            assert!(
                (60..1200).contains(&light),
                "{name}: {light} pixels of the sign"
            );
        }
    }

    #[test]
    fn the_same_name_looks_the_same() {
        assert_eq!(
            icon("Harbor Sync", false, 32),
            icon("Harbor Sync", false, 32)
        );
        assert_ne!(
            icon("Harbor Sync", false, 32),
            icon("Tidewater Mail", false, 32)
        );
    }
}
