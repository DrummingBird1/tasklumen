use super::{Palette, Tokens};
use gpui_kit::{Hsla, Rgba};

/// WCAG 2 contrast of two opaque colours.
fn contrast(a: Hsla, b: Hsla) -> f32 {
    let luminance = |colour: Hsla| {
        let rgb = Rgba::from(colour);
        let channel = |value: f32| {
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(rgb.r) + 0.7152 * channel(rgb.g) + 0.0722 * channel(rgb.b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn the_tokens_of_the_program_can_be_read_and_have_every_theme_with_colours() {
    let tokens = Tokens::get();
    let ids: Vec<_> = tokens.palettes.iter().map(|palette| palette.id).collect();
    assert_eq!(
        ids,
        [
            "light",
            "dark",
            "blueprint",
            "verdigris",
            "heather",
            "blackout",
            "enamel",
            "overcast"
        ]
    );
    assert!(!tokens.system(false).dark);
    assert!(tokens.system(true).dark);
    let sentence = tokens.role("sentence-40");
    assert_eq!(sentence.family, "Segoe UI Variable Display");
    assert_eq!(f32::from(sentence.size), 40.);
    assert_eq!(tokens.role("value").family, "Bahnschrift");
}

#[test]
fn every_text_can_be_read_on_its_grounds() {
    for palette in &Tokens::get().palettes {
        let Palette { id, .. } = palette;
        for (ground, name) in [(palette.layer, "layer"), (palette.well, "well")] {
            let check = |ink: Hsla, least: f32, what: &str| {
                let ratio = contrast(ink, ground);
                assert!(ratio >= least, "{id}: {what} on {name} is {ratio:.2}");
            };
            check(palette.ink, 7., "ink");
            check(palette.ink_2, 4.5, "ink-2");
            check(palette.ink_3, 4.5, "ink-3");
            check(palette.control_edge, 3., "control-edge");
            check(palette.column, 3., "column");
        }
        let ratio = contrast(palette.lit_edge, palette.layer);
        assert!(ratio >= 3., "{id}: lit-edge on layer is {ratio:.2}");
    }
}

#[test]
fn the_shades_under_the_pointer_are_those_of_the_tokens() {
    let file: serde_json::Value = serde_json::from_str(super::TOKENS).unwrap();
    let rule = &file["accentRule"];
    let pair = |name: &str| {
        let light = rule[name]["light"].as_f64().unwrap() as f32;
        let dark = rule[name]["dark"].as_f64().unwrap() as f32;
        (light, dark)
    };
    assert_eq!(pair("hover"), super::HOVER);
    assert_eq!(pair("press"), super::PRESS);
    // A menu entry under the pointer can be told from the menu.
    for palette in &Tokens::get().palettes {
        assert!(palette.hover_raise != palette.raise, "{}", palette.id);
    }
}
