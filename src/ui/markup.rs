use super::{
    Popup,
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
}
pub(super) struct Editor {
    frame: Frame,
    undo: Vec<Frame>,
    tool: Tool,
    area: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<(Point<Pixels>, Point<Pixels>)>,
    busy: bool,
}
impl Frame {
    fn pixel(&self, area: Bounds<Pixels>, pos: Point<Pixels>) -> (u32, u32) {
        let (w, h) = (f32::from(area.size.width), f32::from(area.size.height));
        let scale = (w / self.w as f32).min(h / self.h as f32).max(0.0001);
        let p = pos - area.origin;
        let axis = |v: Pixels, len: f32, n: u32| {
            ((f32::from(v) - (len - n as f32 * scale) / 2.) / scale).clamp(0., (n - 1) as f32)
                as u32
        };
        (axis(p.x, w, self.w), axis(p.y, h, self.h))
    }
}
impl Popup {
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
                w,
                h,
            },
            undo: vec![],
            tool: Tool::Crop,
            area: Default::default(),
            drag: None,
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
        let (a, b) = if tool == Tool::Rotate {
            ((0, 0), (0, 0))
        } else {
            let Some((a, b)) = e.drag.take() else { return };
            let (a, b) = (
                e.frame.pixel(e.area.get(), a),
                e.frame.pixel(e.area.get(), b),
            );
            if a == b {
                cx.notify();
                return;
            }
            (a, b)
        };
        e.busy = true;
        let token = e.area.clone();
        let pic = e.frame.pic.clone();
        let task = cx.background_spawn(async move {
            let im = platform::image::decode_png(&pic.bytes)?.into_rgba8();
            let out = pixels::apply(im, tool, a, b);
            let (w, h) = out.dimensions();
            let mut buf = Cursor::new(vec![]);
            out.write_to(&mut buf, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            Ok::<_, String>(Frame {
                pic: super::commands::png(buf.into_inner()),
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
                    Ok(next) => {
                        e.undo.push(std::mem::replace(&mut e.frame, next));
                        while e.undo.len() > 10
                            || e.undo.iter().map(|f| f.pic.bytes.len()).sum::<usize>()
                                > 64 * 1024 * 1024
                        {
                            e.undo.remove(0);
                        }
                    }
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
        let image = e.frame.pic.clone();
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
            clip.payload = image.bytes.clone();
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
            ("Crop", Tool::Crop),
            ("Blur", Tool::Blur),
            ("Mark", Tool::Highlight),
            ("Box", Tool::Box),
            ("Arrow", Tool::Arrow),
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
        let overlay = e.drag.map(|(a, b)| {
            let o = e.area.get().origin;
            div()
                .absolute()
                .top(a.y.min(b.y) - o.y)
                .left(a.x.min(b.x) - o.x)
                .w((a.x - b.x).abs())
                .h((a.y - b.y).abs())
                .border_2()
                .border_color(p.accent)
                .bg(p.accent.opacity(0.15))
        });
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
                canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full()
                    .left_0()
                    .top_0(),
            )
            .children(overlay)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if let Some(e) = &mut this.viewer.editor
                        && !e.busy
                    {
                        e.drag = Some((event.position, event.position));
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(e) = &mut this.viewer.editor
                    && let Some((a, _)) = e.drag
                {
                    e.drag = (event.pressed_button == Some(MouseButton::Left))
                        .then_some((a, event.position));
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    if let Some(e) = &mut this.viewer.editor
                        && let Some((a, _)) = e.drag
                    {
                        e.drag = Some((a, event.position));
                        let tool = e.tool;
                        this.apply_edit(tool, cx);
                    }
                }),
            );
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
