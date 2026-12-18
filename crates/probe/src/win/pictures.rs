//! The icons of programs.

use super::{ComMemory, GdiObject, owned, text, wide};
use crate::late::query::shell_item;
use tasklumen_core::model::{Icon, Why};
use windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS,
            DeleteDC, GetDIBits, GetObjectW, HBITMAP, HDC,
        },
        UI::{
            Shell::{IShellItem, IShellItemImageFactory, SIGDN_NORMALDISPLAY, SIIGBF_ICONONLY},
            WindowsAndMessaging::{
                DestroyIcon, GetIconInfo, HICON, ICONINFO, PrivateExtractIconsW,
            },
        },
    },
    core::{Error, Interface},
};

owned! {
    /// An icon that was made for us.
    OwnIcon(HICON), |icon| {
        // SAFETY: the icon is valid and belongs only to this value.
        let ended = unsafe { DestroyIcon(icon) };
        debug_assert!(ended.is_ok(), "{ended:?}");
    }
}

owned! {
    /// Something to draw on, only in memory.
    MemoryDc(HDC), |dc| {
        // SAFETY: it is valid and belongs only to this value.
        let ended = unsafe { DeleteDC(dc) };
        debug_assert!(ended.as_bool());
    }
}

/// The first icon in a program file. `None`: there is none. The path has to be checked before. It
/// reads only the file itself, and runs no extension of another program.
pub(crate) fn icon_in(path: &str, size: u16) -> Result<Option<Icon>, Why> {
    let mut name = [0; 260];
    let path = wide(path);
    // Windows takes no longer path here.
    let Some(room) = name.get_mut(..path.len()) else {
        return Ok(None);
    };
    room.copy_from_slice(&path);
    let mut icons = [HICON::default()];
    let edge = i32::from(size);
    // SAFETY: the path ends with a zero. Windows writes no more than one handle.
    let count = unsafe { PrivateExtractIconsW(&name, 0, edge, edge, Some(&mut icons), None, 0) };
    let [icon] = icons;
    if icon.is_invalid() {
        return Ok(None);
    }
    // SAFETY: Windows made this icon for us, and it belongs to nobody yet.
    let icon = unsafe { OwnIcon::own(icon) };
    debug_assert_eq!(count, 1);
    let mut parts = ICONINFO::default();
    // SAFETY: the icon is valid, and Windows writes one record.
    unsafe { GetIconInfo(icon.raw(), &mut parts) }.map_err(|error| super::why(&error))?;
    // SAFETY: both are copies that were made for us. An empty one is not kept.
    let [mask, colour] = [parts.hbmMask, parts.hbmColor]
        .map(|bitmap| unsafe { (!bitmap.is_invalid()).then(|| GdiObject::own(bitmap.into())) });
    // Icons without colours are from before Windows 95.
    let Some(colour) = colour else {
        return Ok(None);
    };
    let (edge, mut pixels) = pixels_of(&colour)?;
    if pixels.iter().all(|[.., cover]| *cover == 0) {
        // It is an old one: a second picture says which pixels are empty.
        let mask = mask.ok_or(Why::SourceFailed)?;
        let (_, mask) = pixels_of(&mask)?;
        for (pixel, [empty, ..]) in pixels.iter_mut().zip(mask) {
            pixel[3] = if empty == 0 { 255 } else { 0 };
        }
    }
    Ok(Some(icon_of(edge, pixels)))
}

/// The icon of an app with a package, by the name that Windows groups its windows by. The thread
/// has to have COM.
pub(crate) fn app_icon(app_id: &str, size: u16) -> Result<Icon, Why> {
    let item: IShellItemImageFactory = shell_item(&format!(r"shell:AppsFolder\{app_id}"))?;
    let size = SIZE {
        cx: size.into(),
        cy: size.into(),
    };
    // SAFETY: the object lives as long as the call. The bitmap is made for us.
    let bitmap = unsafe {
        item.GetImage(size, SIIGBF_ICONONLY)
            .map(|bitmap| GdiObject::own(bitmap.into()))
    };
    let (edge, mut pixels) = pixels_of(&bitmap.map_err(|error| super::why(&error))?)?;
    for [red, green, blue, cover] in &mut pixels {
        for colour in [red, green, blue] {
            *colour = divided(*colour, *cover);
        }
    }
    Ok(icon_of(edge, pixels))
}

/// The name of such an app for people, in their language. The thread has to have COM.
pub(crate) fn app_name(app_id: &str) -> Result<String, Why> {
    let item: IShellItem = shell_item(&format!(r"shell:AppsFolder\{app_id}"))?;
    debug_assert!(!item.as_raw().is_null());
    // SAFETY: the object lives as long as the call.
    let name = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) };
    let name = name.map_err(|error| super::why(&error))?;
    // SAFETY: Windows gave out the text as memory of COM, and nobody else gives it back. It ends
    // with a zero.
    unsafe {
        let memory = ComMemory::own(name.0).ok_or(Why::SourceFailed)?;
        let name = text(windows::core::PCWSTR(memory.raw()).as_wide());
        Ok(name)
    }
}

/// The colours without what covers them.
fn divided(colour: u8, cover: u8) -> u8 {
    let full = u32::from(colour).saturating_mul(255);
    let half = u32::from(cover).div_euclid(2);
    let value = full.saturating_add(half).checked_div(cover.into());
    u8::try_from(value.unwrap_or(0)).unwrap_or(255)
}

fn icon_of(size: u16, pixels: Vec<[u8; 4]>) -> Icon {
    Icon {
        size,
        pixels: pixels.into_flattened().into(),
    }
}

/// The pixels row by row from the top: red, green, blue, and how much it covers.
fn pixels_of(bitmap: &GdiObject) -> Result<(u16, Vec<[u8; 4]>), Why> {
    const LARGEST: i32 = 256;
    let mut about = BITMAP::default();
    // SAFETY: the bitmap is valid, and Windows writes no more than this record.
    let length = unsafe {
        GetObjectW(
            bitmap.raw(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut about).cast()),
        )
    };
    let edge = about.bmWidth;
    if length == 0 || edge != about.bmHeight || !(1..=LARGEST).contains(&edge) {
        return Err(Why::SourceFailed);
    }
    // SAFETY: no pointer is passed, and the new thing belongs to nobody yet.
    let dc = unsafe { MemoryDc::own(CreateCompatibleDC(None)) };
    if dc.raw().is_invalid() {
        return Err(super::why(&Error::from_thread()));
    }
    let mut wanted = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: edge,
            // Less than zero: the first row is the one at the top.
            biHeight: edge.saturating_neg(),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..BITMAPINFOHEADER::default()
        },
        ..BITMAPINFO::default()
    };
    let rows = edge.unsigned_abs();
    let count = rows.saturating_mul(rows) as usize;
    let mut pixels = vec![[0_u8; 4]; count];
    // SAFETY: the bitmap is valid and not selected into anything. Windows writes `rows` rows of
    // `rows` pixels with 4 bytes each, for which there is room.
    let read = unsafe {
        GetDIBits(
            dc.raw(),
            HBITMAP(bitmap.raw().0),
            0,
            rows,
            Some(pixels.as_mut_ptr().cast()),
            &mut wanted,
            DIB_RGB_COLORS,
        )
    };
    if read != edge {
        return Err(Why::SourceFailed);
    }
    // Windows begins with blue.
    for pixel in &mut pixels {
        pixel.swap(0, 2);
    }
    Ok((u16::try_from(edge).unwrap_or(0), pixels))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::system_folder;

    #[test]
    fn a_program_has_an_icon_with_empty_corners() {
        let path = format!(r"{}\taskmgr.exe", system_folder());
        for size in [16, 32, 256] {
            let icon = icon_in(&path, size).unwrap().unwrap();
            assert_eq!(icon.size, size);
            assert_eq!(icon.pixels.len(), usize::from(size).pow(2) * 4);
            let covers = || icon.pixels.iter().skip(3).step_by(4);
            assert!(covers().any(|cover| *cover > 200), "{size}");
        }
        // A program without an icon, and a file that is none.
        for name in ["ntdll.dll", r"drivers\etc\hosts"] {
            let path = format!(r"{}\{name}", system_folder());
            assert_eq!(icon_in(&path, 32), Ok(None), "{name}");
        }
        let long = format!(r"C:\{}", "x".repeat(300));
        assert_eq!(icon_in(&long, 32), Ok(None));
    }

    #[test]
    fn a_colour_comes_out_from_under_its_cover() {
        assert_eq!(divided(0, 0), 0);
        assert_eq!(divided(128, 255), 128);
        assert_eq!(divided(64, 128), 128);
        assert_eq!(divided(200, 100), 255);
    }
}
