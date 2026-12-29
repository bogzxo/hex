//! The mark of Hex, the sun over the water. Every drawing of it is in one file, made by `packaging/mark.py`.

use std::sync::LazyLock;

use horizon_ui::app_icon::AppIcon;

/// An icon file of Windows with a drawing for each size. The program and its windows have the same one.
pub const FILE: &[u8] = include_bytes!("../../assets/mark/hexrs.ico");

/// The mark, for whatever shows it.
pub static ICON: LazyLock<AppIcon> = LazyLock::new(|| AppIcon::new(FILE));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_bar_the_taskbar_and_the_welcome_screen_find_their_own_size() {
        // 16, 24 and 64 at 100, 125, 150 and 200 %, and one for which there is only the next larger one.
        for (pixels, drawn) in [16, 20, 24, 32, 30, 36, 48, 64, 96, 128].map(|size| (size, size)).into_iter().chain([(22, 24)]) {
            let drawing = ICON.drawing(pixels).expect("the mark is an icon file of PNG files");
            assert_eq!((drawing.width(), drawing.height()), (drawn, drawn), "{pixels} px");
        }
    }
}
