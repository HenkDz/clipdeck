//! Image-space strokes shared by the editor canvas and the PNG renderer.
use super::pixels::Tool;
use gpui::{PathBuilder, Window, point, px};
use std::sync::Arc;
type Pt = (f32, f32);
pub(super) type Layer = Vec<Arc<Shape>>;
pub(super) struct Shape {
    points: Vec<Pt>,
    width: f32,
    color: u32,
    closed: bool,
}
const RED: u32 = 0xf23832ff;
const WHITE: u32 = 0xffffffff;
fn oval((x, y): Pt, rx: f32, ry: f32) -> Vec<Pt> {
    let count = ((rx.max(ry).sqrt() * 8.) as usize).clamp(32, 512);
    (0..count)
        .map(|i| {
            let (s, c) = (i as f32 * std::f32::consts::TAU / count as f32).sin_cos();
            (x + c * rx, y + s * ry)
        })
        .collect()
}
// Compact single-line numerals keep badge exports independent of installed fonts.
const DIGITS: [&[(u8, u8)]; 10] = [
    &[
        (2, 0),
        (4, 0),
        (6, 2),
        (6, 8),
        (4, 10),
        (2, 10),
        (0, 8),
        (0, 2),
        (2, 0),
    ],
    &[(0, 3), (3, 0), (3, 10)],
    &[(0, 2), (2, 0), (4, 0), (6, 2), (6, 4), (0, 10), (6, 10)],
    &[
        (0, 0),
        (6, 0),
        (2, 5),
        (5, 5),
        (6, 7),
        (6, 8),
        (4, 10),
        (1, 10),
        (0, 9),
    ],
    &[(5, 10), (5, 0), (0, 7), (7, 7)],
    &[
        (6, 0),
        (0, 0),
        (0, 5),
        (4, 4),
        (6, 6),
        (6, 8),
        (4, 10),
        (1, 10),
        (0, 9),
    ],
    &[
        (5, 0),
        (3, 0),
        (0, 4),
        (0, 8),
        (2, 10),
        (4, 10),
        (6, 8),
        (6, 6),
        (4, 4),
        (0, 5),
    ],
    &[(0, 0), (6, 0), (2, 10)],
    &[
        (3, 5),
        (0, 3),
        (0, 1),
        (2, 0),
        (4, 0),
        (6, 1),
        (6, 3),
        (0, 7),
        (0, 9),
        (2, 10),
        (4, 10),
        (6, 9),
        (6, 7),
        (3, 5),
    ],
    &[
        (1, 10),
        (3, 10),
        (6, 6),
        (6, 2),
        (4, 0),
        (2, 0),
        (0, 2),
        (0, 4),
        (2, 6),
        (6, 5),
    ],
];
pub(super) fn draw(tool: Tool, path: &[Pt], size: (u32, u32), step: u32) -> Layer {
    let mut layer = vec![];
    let Some(&a) = path.first() else { return layer };
    let b = *path.last().unwrap();
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let width = (size.0.max(size.1) as f32 / 320.).clamp(2., 24.);
    let mut add = |points: Vec<Pt>, width, color, closed| {
        layer.push(Arc::new(Shape {
            points,
            width,
            color,
            closed,
        }));
    };
    match tool {
        Tool::Arrow => {
            let len = dx.hypot(dy);
            if len < 1. {
                return layer;
            }
            let (u, v) = (dx / len, dy / len);
            let head = (width * 5.).min(len * 0.55);
            let base = (b.0 - u * head, b.1 - v * head);
            add(
                vec![a, (base.0 + u * head * 0.25, base.1 + v * head * 0.25)],
                width,
                RED,
                false,
            );
            add(
                vec![
                    b,
                    (base.0 - v * head * 0.46, base.1 + u * head * 0.46),
                    (base.0 + v * head * 0.46, base.1 - u * head * 0.46),
                ],
                0.,
                RED,
                true,
            );
        }
        Tool::Pen if path.len() == 1 => add(oval(a, width / 2., width / 2.), 0., RED, true),
        Tool::Pen => add(path.to_vec(), width, RED, false),
        Tool::Circle => add(
            oval((a.0 + dx / 2., a.1 + dy / 2.), dx.abs() / 2., dy.abs() / 2.),
            width,
            RED,
            true,
        ),
        Tool::Step => {
            let r = (width * 4.5).max(12.).min(size.0.min(size.1) as f32 / 2.);
            let (x, y) = (
                a.0.clamp(r, size.0 as f32 - r),
                a.1.clamp(r, size.1 as f32 - r),
            );
            add(oval((x, y), r, r), 0., WHITE, true);
            add(oval((x, y), r * 0.91, r * 0.91), 0., RED, true);
            let text = step.to_string();
            let unit = r * (0.108f32).min(1.46 / (9. * text.len() as f32 - 3.));
            for (i, digit) in text.bytes().enumerate() {
                let center = x + (i as f32 - (text.len() - 1) as f32 / 2.) * 9. * unit;
                add(
                    DIGITS[(digit - b'0') as usize]
                        .iter()
                        .map(|&(i, j)| {
                            (center + (i as f32 - 3.) * unit, y + (j as f32 - 5.) * unit)
                        })
                        .collect(),
                    unit * 1.7,
                    WHITE,
                    false,
                );
            }
        }
        Tool::Box | Tool::Highlight | Tool::Crop | Tool::Blur => {
            let corners = vec![a, (b.0, a.1), b, (a.0, b.1)];
            match tool {
                Tool::Box => add(corners, width, RED, true),
                Tool::Highlight => add(corners, 0., 0xffda0c80, true),
                _ => {
                    add(corners.clone(), 0., 0x368bf02a, true);
                    add(corners, width / 2., 0x368bf0ff, true);
                }
            }
        }
        Tool::Rotate => {}
    }
    layer
}
pub(super) fn paint(
    layer: &Layer,
    origin: gpui::Point<gpui::Pixels>,
    scale: f32,
    window: &mut Window,
) {
    for s in layer {
        let at = |(x, y): Pt| origin + point(px(x * scale), px(y * scale));
        let mut p = if s.width == 0. {
            PathBuilder::fill()
        } else {
            PathBuilder::stroke(px(s.width * scale))
        };
        p.move_to(at(s.points[0]));
        for pt in &s.points[1..] {
            p.line_to(at(*pt))
        }
        if s.closed {
            p.close()
        }
        if let Ok(p) = p.build() {
            window.paint_path(p, gpui::rgba(s.color))
        }
    }
}
pub(super) fn flatten(img: &mut image::RgbaImage, layer: &Layer) -> Result<(), String> {
    use image::Pixel;
    use tiny_skia::*;
    if layer.is_empty() {
        return Ok(());
    }
    let mut overlay = Pixmap::new(img.width(), img.height()).ok_or("Image too large")?;
    for s in layer {
        let mut p = tiny_skia::PathBuilder::new();
        p.move_to(s.points[0].0, s.points[0].1);
        for &(x, y) in &s.points[1..] {
            p.line_to(x, y)
        }
        if s.closed {
            p.close()
        }
        let Some(path) = p.finish() else { continue };
        let [r, g, b, a] = s.color.to_be_bytes();
        let mut paint = Paint::default();
        paint.set_color_rgba8(r, g, b, a);
        if s.width == 0. {
            overlay.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        } else {
            let stroke = Stroke {
                width: s.width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            overlay.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }
    for (dst, src) in img.pixels_mut().zip(overlay.pixels()) {
        if src.alpha() != 0 {
            let c = src.demultiply();
            dst.blend(&image::Rgba([c.red(), c.green(), c.blue(), c.alpha()]));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Tool, draw, flatten};
    use image::RgbaImage;
    fn painted(tool: Tool, path: &[(f32, f32)], step: u32) -> RgbaImage {
        let mut img = RgbaImage::new(200, 100);
        let marks = draw(tool, path, img.dimensions(), step);
        flatten(&mut img, &marks).unwrap();
        img
    }
    #[test]
    fn arrow_has_head_and_no_selection_box() {
        let im = painted(Tool::Arrow, &[(15., 50.), (180., 50.)], 1);
        assert!(im[(100, 50)][3] > 0);
        assert!(im[(171, 53)][3] > 0);
        assert_eq!(im[(100, 53)][3], 0);
        assert_eq!(im[(184, 50)][3], 0);
    }
    #[test]
    fn circle_is_hollow_and_pen_follows_bends() {
        let im = painted(Tool::Circle, &[(120., 90.), (40., 10.)], 1);
        assert_eq!(im[(80, 50)][3], 0);
        assert!(im[(80, 10)][3] > 0);
        let im = painted(Tool::Pen, &[(10., 10.), (100., 90.), (190., 10.)], 1);
        assert!(im[(100, 89)][3] > 0);
        assert_eq!(im[(100, 10)][3], 0);
    }
    #[test]
    fn badges_fit_edges_and_render_distinct_numbers() {
        let badge = |n| painted(Tool::Step, &[(0., 0.)], n);
        assert_ne!(badge(1), badge(2));
        assert_ne!(badge(2), badge(12));
        assert_eq!(badge(1)[(12, 12)][3], 255);
        assert_eq!(badge(3)[(25, 12)][3], 0);
    }
}
