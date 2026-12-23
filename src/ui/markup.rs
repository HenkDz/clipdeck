use super::{
    Popup, ink,
    pixels::{self, Tool},
    popup::{Status, View},
    theme::{META, S1, S2, palette},
    widgets::button,
};
use crate::{clip::Clip, platform};
use gpui::*;
use std::{cell::Cell, io::Cursor, rc::Rc, sync::Arc};

#[derive(Clone)]
struct Frame {
    pic: Arc<Image>,
    w: u32,
    h: u32,
    marks: ink::Layer,
    step: u32,
}
pub(super) struct Editor {
    frame: Frame,
    undo: Vec<Frame>,
    tool: Tool,
    area: Rc<Cell<Bounds<Pixels>>>,
    drag: Vec<(f32, f32)>,
    busy: bool,
}
fn fit(area: Bounds<Pixels>, w: u32, h: u32) -> (Bounds<Pixels>, f32) {
    let scale = (f32::from(area.size.width) / w as f32)
        .min(f32::from(area.size.height) / h as f32)
        .max(0.0001);
    let span = size(px(w as f32 * scale), px(h as f32 * scale));
    let origin = area.origin
        + point(
            (area.size.width - span.width) / 2.,
            (area.size.height - span.height) / 2.,
        );
    (Bounds::new(origin, span), scale)
}
impl Editor {
    fn track(&mut self, pos: Point<Pixels>, shift: bool) {
        let (bounds, scale) = fit(self.area.get(), self.frame.w, self.frame.h);
        if self.drag.is_empty() && !bounds.contains(&pos) {
            return;
        }
        let p = pos - bounds.origin;
        let mut at = (
            (f32::from(p.x) / scale).clamp(0., (self.frame.w - 1) as f32),
            (f32::from(p.y) / scale).clamp(0., (self.frame.h - 1) as f32),
        );
        if shift
            && self.tool == Tool::Circle
            && let Some(&(x, y)) = self.drag.first()
        {
            let (dx, dy) = (at.0 - x, at.1 - y);
            let d = dx.abs().min(dy.abs());
            at = (x + dx.signum() * d, y + dy.signum() * d);
        }
        if self.tool != Tool::Pen {
            self.drag.truncate(1);
        }
        if self.drag.last() != Some(&at) {
            self.drag.push(at)
        }
    }
    fn live(&self) -> ink::Layer {
        ink::draw(
            self.tool,
            &self.drag,
            (self.frame.w, self.frame.h),
            self.frame.step,
        )
    }
    fn annotate(&mut self, tool: Tool, path: &[(f32, f32)]) {
        let mut next = self.frame.clone();
        next.marks
            .extend(ink::draw(tool, path, (next.w, next.h), next.step));
        if tool == Tool::Step {
            next.step += 1
        }
        self.commit(next);
    }
    fn commit(&mut self, next: Frame) {
        self.undo.push(std::mem::replace(&mut self.frame, next));
        if self.undo.len() > 48 {
            self.undo.remove(0);
        }
        let mut bytes = 0;
        let mut last = &self.frame.pic;
        let mut keep = 0;
        for frame in self.undo.iter().rev() {
            if !Arc::ptr_eq(last, &frame.pic) {
                bytes += frame.pic.bytes.len();
                last = &frame.pic;
            }
            if bytes > 64 * 1024 * 1024 {
                break;
            }
            keep += 1;
        }
        self.undo.drain(..self.undo.len() - keep);
    }
}
impl Frame {
    fn raster(&self) -> Result<image::RgbaImage, String> {
        let mut im = platform::image::decode_png(&self.pic.bytes)?.into_rgba8();
        ink::flatten(&mut im, &self.marks)?;
        Ok(im)
    }
}
impl Popup {
    fn finish_drawing(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = &mut self.viewer.editor
            && !e.drag.is_empty()
        {
            e.track(event.position, event.modifiers.shift);
            let tool = e.tool;
            self.apply_edit(tool, cx);
        }
    }
    pub(super) fn begin_markup(&mut self, cx: &mut Context<Self>) {
        let View::Image {
            image: Some(pic), ..
        } = &self.view
        else {
            return;
        };
        let Ok((w, h)) =
            image::ImageReader::with_format(Cursor::new(&pic.bytes), image::ImageFormat::Png)
                .into_dimensions()
        else {
            return;
        };
        self.viewer.editor = Some(Editor {
            frame: Frame {
                pic: pic.clone(),
                marks: vec![],
                step: 1,
                w,
                h,
            },
            undo: vec![],
            tool: Tool::Arrow,
            area: Default::default(),
            drag: vec![],
            busy: false,
        });
        self.status = None;
        cx.notify();
    }
    pub(super) fn undo_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = &mut self.viewer.editor
            && !e.busy
            && let Some(prev) = e.undo.pop()
        {
            e.drag.clear();
            e.frame = prev;
            cx.notify();
        }
    }
    fn apply_edit(&mut self, tool: Tool, cx: &mut Context<Self>) {
        let Some(e) = &mut self.viewer.editor else {
            return;
        };
        if e.busy {
            return;
        }
        let path = std::mem::take(&mut e.drag);
        let a = path.first().copied().unwrap_or_default();
        let b = path.last().copied().unwrap_or_default();
        cx.notify();
        if a == b && !matches!(tool, Tool::Pen | Tool::Step | Tool::Rotate) {
            return;
        }
        if !matches!(tool, Tool::Crop | Tool::Rotate | Tool::Blur) {
            e.annotate(tool, &path);
            return;
        }
        let (a, b) = ((a.0 as u32, a.1 as u32), (b.0 as u32, b.1 as u32));
        e.busy = true;
        let token = e.area.clone();
        let frame = e.frame.clone();
        let task = cx.background_spawn(async move {
            let im = frame.raster()?;
            let out = pixels::apply(im, tool, a, b);
            let (w, h) = out.dimensions();
            let mut buf = Cursor::new(vec![]);
            out.write_to(&mut buf, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            Ok::<_, String>(Frame {
                pic: super::commands::png(buf.into_inner()),
                marks: vec![],
                step: frame.step,
                w,
                h,
            })
        });
        cx.spawn(async move |this, cx| {
            let done = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(e) = &mut this.viewer.editor else {
                    return;
                };
                if !Rc::ptr_eq(&token, &e.area) {
                    return;
                }
                e.busy = false;
                match done {
                    Ok(next) => e.commit(next),
                    Err(err) => this.status = Some(Status::Error(err)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn export_edit(&mut self, paste: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &self.viewer.editor else { return };
        if e.busy {
            return;
        }
        let frame = e.frame.clone();
        let cb = self.clipboard;
        let keep = platform::keep();
        let target = if keep {
            platform::last_app()
        } else {
            self.target
        };
        let delay = self.config.paste_delay_ms;
        if paste && !keep {
            platform::hide_popup(window);
        }
        let task = cx.background_spawn(async move {
            let mut clip = Clip::text(String::new(), "Clipdeck".into());
            clip.kind = "image".into();
            clip.payload = if frame.marks.is_empty() {
                frame.pic.bytes.clone()
            } else {
                let mut buf = Cursor::new(Vec::new());
                frame
                    .raster()?
                    .write_to(&mut buf, image::ImageFormat::Png)
                    .map_err(|e| e.to_string())?;
                buf.into_inner()
            };
            cb.write_clip(&clip, false).map_err(|e| e.to_string())?;
            if paste {
                std::thread::sleep(std::time::Duration::from_millis(delay));
                target.paste().map_err(|e| e.to_string())?;
            }
            Ok::<_, String>(())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.status = Some(match result {
                    Ok(()) => Status::Info(
                        if paste {
                            "Edited image pasted"
                        } else {
                            "Edited image copied"
                        }
                        .into(),
                    ),
                    Err(e) => Status::Error(e),
                });
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn markup(&self, e: &Editor, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let bounds = e.area.clone();
        let tools = [
            ("Arrow", Tool::Arrow),
            ("Pen", Tool::Pen),
            ("Circle", Tool::Circle),
            ("Box", Tool::Box),
            ("Steps", Tool::Step),
            ("Highlight", Tool::Highlight),
            ("Blur", Tool::Blur),
            ("Crop", Tool::Crop),
            ("Rotate", Tool::Rotate),
        ];
        let actions = vec![
            button("undo", None, "Undo", false, p)
                .on_click(cx.listener(|this, _, _, cx| this.undo_edit(cx)))
                .into_any_element(),
            button("copy-edit", None, "Copy", false, p)
                .on_click(cx.listener(|this, _, w, cx| this.export_edit(false, w, cx)))
                .into_any_element(),
            button("paste-edit", None, "Paste", true, p)
                .on_click(cx.listener(|this, _, w, cx| this.export_edit(true, w, cx)))
                .into_any_element(),
        ];
        let (w, h) = (e.frame.w, e.frame.h);
        let marks = e.frame.marks.clone();
        let live = e.live();
        let surface = div()
            .id("edit-surface")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(p.well)
            .child(
                img(e.frame.pic.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            )
            .child(
                canvas(
                    move |b, _, _| bounds.set(b),
                    move |area, _, window, _| {
                        let (bounds, scale) = fit(area, w, h);
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            ink::paint(&marks, bounds.origin, scale, window);
                            ink::paint(&live, bounds.origin, scale, window);
                        });
                    },
                )
                .absolute()
                .size_full()
                .left_0()
                .top_0(),
            )
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if let Some(e) = &mut this.viewer.editor
                        && !e.busy
                    {
                        e.drag.clear();
                        e.track(event.position, event.modifiers.shift);
                        if e.tool == Tool::Step && !e.drag.is_empty() {
                            this.apply_edit(Tool::Step, cx)
                        }
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(e) = &mut this.viewer.editor
                    && !e.drag.is_empty()
                {
                    if event.pressed_button == Some(MouseButton::Left) {
                        e.track(event.position, event.modifiers.shift)
                    } else {
                        e.drag.clear()
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_drawing))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_drawing));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(S2)
            .child(self.bar("Edit copy".into(), None, actions, cx))
            .child(div().flex().flex_wrap().justify_center().gap(S1).children(
                tools.into_iter().map(|(name, tool)| {
                    button(name, None, name, tool == e.tool, p).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if tool == Tool::Rotate {
                                this.apply_edit(tool, cx);
                            } else if let Some(e) = &mut this.viewer.editor {
                                e.drag.clear();
                                e.tool = tool;
                                cx.notify();
                            }
                        },
                    ))
                }),
            ))
            .child(surface)
            .child(
                div()
                    .text_size(META)
                    .text_color(p.muted)
                    .text_center()
                    .pb(S2)
                    .child(if e.busy {
                        "Applying edit…".to_string()
                    } else if e.tool == Tool::Circle {
                        "Drag for an oval  ·  Hold Shift for a circle".to_string()
                    } else if e.tool == Tool::Step {
                        format!("Click to place step {}  ·  Ctrl+Z to undo", e.frame.step)
                    } else {
                        format!(
                            "{} × {}  ·  Drag to apply  ·  Original preserved",
                            e.frame.w, e.frame.h
                        )
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Editor, Frame, Tool};
    use gpui::{Bounds, point, px, size};
    fn editor() -> Editor {
        let e = Editor {
            frame: Frame {
                pic: crate::ui::commands::png(vec![]),
                w: 400,
                h: 200,
                marks: vec![],
                step: 1,
            },
            undo: vec![],
            tool: Tool::Circle,
            area: Default::default(),
            drag: vec![],
            busy: false,
        };
        e.area.set(Bounds::new(
            point(px(10.), px(10.)),
            size(px(200.), px(200.)),
        ));
        e
    }
    #[test]
    fn scale_letterbox_and_circle_constraint() {
        let mut e = editor();
        e.track(point(px(30.), px(15.)), false);
        assert!(e.drag.is_empty());
        e.track(point(px(30.), px(80.)), false);
        e.track(point(px(120.), px(120.)), true);
        assert_eq!(e.drag, [(40., 40.), (120., 120.)]);
        e.track(point(px(500.), px(500.)), false);
        assert_eq!(e.drag, [(40., 40.), (399., 199.)]);
    }
    #[test]
    fn numbering_survives_tool_changes_and_undo() {
        let mut e = editor();
        for step in 1..=3 {
            assert_eq!(e.frame.step, step);
            e.annotate(Tool::Step, &[(30., 30.)]);
            if step == 1 {
                e.annotate(Tool::Pen, &[(10., 5.)]);
            }
        }
        assert_eq!(e.frame.step, 4);
        e.frame = e.undo.pop().unwrap();
        assert_eq!(e.frame.step, 3);
        assert_eq!(e.frame.marks.len(), 7);
    }
}
