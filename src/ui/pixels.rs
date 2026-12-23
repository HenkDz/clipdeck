use image::RgbaImage;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tool {
    Crop,
    Blur,
    Highlight,
    Box,
    Arrow,
    Pen,
    Circle,
    Step,
    Rotate,
}
pub(super) fn apply(mut img: RgbaImage, tool: Tool, a: (u32, u32), b: (u32, u32)) -> RgbaImage {
    use image::imageops::*;
    let (x, y) = (a.0.min(b.0), a.1.min(b.1));
    let (w, h) = (a.0.abs_diff(b.0) + 1, a.1.abs_diff(b.1) + 1);
    match tool {
        Tool::Rotate => return rotate90(&img),
        Tool::Crop => return crop_imm(&img, x, y, w, h).to_image(),
        Tool::Blur => {
            let tile = crop_imm(&img, x, y, w, h).to_image();
            let small = resize(
                &tile,
                (w / 12).max(1),
                (h / 12).max(1),
                FilterType::Triangle,
            );
            replace(
                &mut img,
                &resize(&blur(&small, 1.1), w, h, FilterType::Triangle),
                x as i64,
                y as i64,
            );
        }
        _ => unreachable!("vector tool"),
    }
    img
}
#[cfg(test)]
mod tests {
    use super::{Tool, apply};
    use image::{Rgba, RgbaImage};
    #[test]
    fn edits_keep_original_and_obey_edges() {
        let im = RgbaImage::from_fn(64, 32, |x, y| Rgba([x as u8, y as u8, 80, 255]));
        let edit = |t| apply(im.clone(), t, (63, 31), (12, 3));
        assert_eq!(edit(Tool::Rotate).dimensions(), (32, 64));
        assert_eq!(edit(Tool::Crop).dimensions(), (52, 29));
        {
            let out = edit(Tool::Blur);
            assert_ne!(out, im);
            assert_eq!(out[(0, 0)], im[(0, 0)]);
        }
        assert_eq!(im[(12, 3)], Rgba([12, 3, 80, 255]));
    }
}
