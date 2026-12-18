//! The colours, type and sizes of `tokens.json`, the only source of these values (`system.md` 3).

use gpui_kit::{FontWeight, Hsla, Pixels, px};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::OnceLock};

const TOKENS: &str = include_str!("../tokens.json");

/// The colours of one theme, by their role.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub id: &'static str,
    pub dark: bool,
    pub accent: Hsla,
    pub mica_flat: Hsla,
    pub layer: Hsla,
    pub well: Hsla,
    pub raise: Hsla,
    pub ink: Hsla,
    pub ink_2: Hsla,
    pub ink_3: Hsla,
    pub ink_off: Hsla,
    pub rule: Hsla,
    pub rule_strong: Hsla,
    pub control_edge: Hsla,
    pub column: Hsla,
    pub column_2: Hsla,
    pub lit: Hsla,
    pub lit_edge: Hsla,
    pub slot: Hsla,
    pub slot_edge: Hsla,
    pub tile_1: Hsla,
    pub tile_2: Hsla,
    pub tile_3: Hsla,
    pub critical: Hsla,
    pub shadow: Hsla,
}

/// How a kind of text looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeRole {
    pub family: &'static str,
    pub size: Pixels,
    pub line: Pixels,
    pub weight: FontWeight,
    /// For names, resources and values that stand out.
    pub strong: FontWeight,
}

/// Everything of `tokens.json` that the views use so far.
pub struct Tokens {
    /// The themes with their own colours, in the order of the settings. The two of high contrast take
    /// the colours of Windows and come with the accessibility work.
    pub palettes: Vec<Palette>,
    roles: BTreeMap<String, TypeRole>,
    pub space: Vec<f32>,
}

impl Tokens {
    pub fn get() -> &'static Self {
        static TOKENS_ONCE: OnceLock<Tokens> = OnceLock::new();
        TOKENS_ONCE.get_or_init(|| {
            // A test makes sure that the file in the program can be read.
            serde_json::from_str::<File>(TOKENS)
                .map(Self::from)
                .unwrap_or_else(|error| panic!("tokens.json: {error}"))
        })
    }

    pub fn palette(&self, id: &str) -> Option<&Palette> {
        self.palettes.iter().find(|palette| palette.id == id)
    }

    /// The light or the dark theme, as chosen in Windows.
    pub fn system(&self, dark: bool) -> &Palette {
        let id = if dark { "dark" } else { "light" };
        self.palette(id).unwrap_or(&self.palettes[0])
    }

    /// A type role such as `sentence-40`, `body` or `value`.
    pub fn role(&self, name: &str) -> TypeRole {
        self.roles.get(name).copied().unwrap_or(TypeRole {
            family: "Segoe UI",
            size: px(14.),
            line: px(20.),
            weight: FontWeight::NORMAL,
            strong: FontWeight::SEMIBOLD,
        })
    }
}

#[derive(Deserialize)]
struct File {
    #[serde(rename = "themeOrder")]
    theme_order: Vec<String>,
    themes: BTreeMap<String, ThemeEntry>,
    #[serde(rename = "type")]
    kind: TypeFile,
    space: Vec<f32>,
}

#[derive(Deserialize)]
struct ThemeEntry {
    mode: String,
    accent: String,
    #[serde(flatten)]
    roles: BTreeMap<String, serde_json::Value>,
}

#[derive(Deserialize)]
struct TypeFile {
    families: BTreeMap<String, Vec<String>>,
    roles: BTreeMap<String, RoleEntry>,
}

#[derive(Deserialize)]
struct RoleEntry {
    family: String,
    size: f32,
    line: f32,
    weight: f32,
    strong: f32,
}

impl From<File> for Tokens {
    fn from(file: File) -> Self {
        let palettes = file
            .theme_order
            .iter()
            .filter_map(|id| palette(leak(id), file.themes.get(id)?))
            .collect();
        let roles = file
            .kind
            .roles
            .iter()
            .map(|(name, role)| {
                let family = file
                    .kind
                    .families
                    .get(&role.family)
                    .and_then(|names| names.first())
                    .map_or("Segoe UI", |name| leak(name));
                let role = TypeRole {
                    family,
                    size: px(role.size),
                    line: px(role.line),
                    weight: FontWeight(role.weight),
                    strong: FontWeight(role.strong),
                };
                (name.clone(), role)
            })
            .collect();
        Self {
            palettes,
            roles,
            space: file.space,
        }
    }
}

/// The tokens live as long as the program; there are a few dozen short names.
fn leak(text: &str) -> &'static str {
    Box::leak(text.to_owned().into_boxed_str())
}

/// `None` for a theme that takes its colours from Windows.
fn palette(id: &'static str, entry: &ThemeEntry) -> Option<Palette> {
    let role = |name: &str| colour(entry.roles.get(name)?.as_str()?);
    Some(Palette {
        id,
        dark: entry.mode == "dark",
        accent: colour(&entry.accent)?,
        mica_flat: role("mica-flat")?,
        layer: role("layer")?,
        well: role("well")?,
        raise: role("raise")?,
        ink: role("ink")?,
        ink_2: role("ink-2")?,
        ink_3: role("ink-3")?,
        ink_off: role("ink-off")?,
        rule: role("rule")?,
        rule_strong: role("rule-strong")?,
        control_edge: role("control-edge")?,
        column: role("column")?,
        column_2: role("column-2")?,
        lit: role("lit")?,
        lit_edge: role("lit-edge")?,
        slot: role("slot")?,
        slot_edge: role("slot-edge")?,
        tile_1: role("tile-1")?,
        tile_2: role("tile-2")?,
        tile_3: role("tile-3")?,
        critical: role("critical")?,
        shadow: role("shadow")?,
    })
}

/// `#RRGGBB`.
fn colour(hex: &str) -> Option<Hsla> {
    let digits = hex.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some(gpui_kit::rgb(value).into())
}

#[cfg(test)]
mod tests;
