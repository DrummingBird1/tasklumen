//! The icons of the library, and the few that the views add to them.

use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

gpui_kit::assets::icon_assets!(Extra, [Leaf]);

/// What the window loads its icons from.
#[derive(Clone, Copy, Debug, Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match Extra.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = Extra.list(path)?;
        all.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(all)
    }
}

/// The leaf of efficiency mode, as Windows shows it.
pub(crate) fn leaf() -> gpui_kit::component::Icon {
    gpui_kit::component::Icon::empty().path(gpui_kit::assets::IconName::Leaf.path())
}

#[cfg(test)]
mod tests {
    use super::Assets;
    use gpui_kit::AssetSource as _;

    #[test]
    fn the_added_icon_and_those_of_the_library_are_found() {
        for path in ["icons/leaf.svg", "icons/copy.svg", "icons/folder-open.svg"] {
            assert!(Assets.load(path).unwrap().is_some(), "{path}");
        }
    }
}
