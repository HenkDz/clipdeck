use image::{Rgba, RgbaImage};
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tool {
    Crop,
    Blur,
    Highlight,
    Box,
    Arrow,
    Rotate,
}
pub(super) fn apply(mut img: RgbaImage, tool: Tool, a: (u32, u32), b: (u32, u32)) -> RgbaImage {
    use image::imageops::*;
    let (x, y) = (a.0.min(b.0), a.1.min(b.1));
    let (w, h) = (a.0.abs_diff(b.0) + 1, a.1.abs_diff(b.1) + 1);
    let stroke = (img.width().max(img.height()) / 400).clamp(2, 18);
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
        Tool::Box | Tool::Highlight => {
            for i in 0..w {
                for j in 0..h {
                    let p = img.get_pixel_mut(x + i, y + j);
                    if tool == Tool::Highlight {
                        for (c, t) in p.0.iter_mut().zip([255u16, 218, 12]) {
                            *c = ((*c as u16 + t) / 2) as u8;
                        }
                    } else if i.min(j).min(w - 1 - i).min(h - 1 - j) < stroke {
                        *p = Rgba([242, 68, 54, 255]);
                    }
                }
            }
        }
        Tool::Arrow => {
            let (dx, dy) = (b.0 as f32 - a.0 as f32, b.1 as f32 - a.1 as f32);
            let length = dx.hypot(dy).max(1.);
            let head = (stroke as f32 * 6.).min(length * 0.4);
            for angle in [0f32, 0.52, -0.52] {
                let len = if angle == 0. { length } else { head };
                let (sin, cos) = angle.sin_cos();
                for i in 0..=len.ceil() as u32 {
                    let t = i as f32 / length;
                    let cx = (b.0 as f32 - (dx * cos - dy * sin) * t).round() as i32;
                    let cy = (b.1 as f32 - (dy * cos + dx * sin) * t).round() as i32;
                    let r = stroke as i32 / 2;
                    for xx in cx - r..=cx + r {
                        for yy in cy - r..=cy + r {
                            if let Some(p) = img.get_pixel_mut_checked(xx as u32, yy as u32) {
                                *p = Rgba([242, 68, 54, 255]);
                            }
                        }
                    }
                }
            }
        }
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
        for tool in [Tool::Box, Tool::Arrow, Tool::Blur, Tool::Highlight] {
            let out = edit(tool);
            assert_ne!(out, im);
            assert_eq!(out[(0, 0)], im[(0, 0)]);
        }
        assert_eq!(im[(12, 3)], Rgba([12, 3, 80, 255]));
    }
}
