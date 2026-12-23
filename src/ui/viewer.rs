use super::{
    Popup,
    commands::{Command, png, size_label},
    popup::{Status, View},
    theme::{META, S1, S2, palette},
};
use crate::platform;
use gpui::*;
use gpui_kit_assets::IconName;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Default)]
pub(super) struct Viewer {
    pub(super) editor: Option<super::markup::Editor>,
    ids: Vec<i64>,
    index: usize,
    cache: HashMap<i64, (Arc<Image>, String)>,
    loading: HashSet<i64>,
    thumbs: Vec<(usize, Arc<Image>)>,
    zoom: f32,
    pan: Point<Pixels>,
    drag: Option<Point<Pixels>>,
}
impl Viewer {
    fn adjacent(&self, right: bool) -> Option<usize> {
        if right {
            (self.index + 1 < self.ids.len()).then_some(self.index + 1)
        } else {
            self.index.checked_sub(1)
        }
    }
}
impl Popup {
    pub(super) fn start_images(&mut self, id: i64, cx: &mut Context<Self>) -> Result<(), String> {
        let ids = self
            .store
            .borrow()
            .image_ids(&self.input.read(cx).value(), self.filter)
            .map_err(|e| e.to_string())?;
        let index = ids
            .iter()
            .position(|i| *i == id)
            .ok_or("Image no longer available")?;
        self.viewer = Viewer {
            ids,
            ..Default::default()
        };
        self.view.open(
            &mut self.history,
            View::Image {
                id,
                image: None,
                caption: String::new(),
            },
        );
        self.show_image(index, cx);
        Ok(())
    }
    pub(super) fn step_image(&mut self, right: bool, cx: &mut Context<Self>) {
        if let Some(ix) = self.viewer.adjacent(right) {
            self.show_image(ix, cx);
        }
    }
    pub(super) fn remove_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Image { id, .. } = self.view else {
            return;
        };
        let result = self.store.borrow_mut().delete(id);
        if let Err(e) = result {
            self.status = Some(Status::Error(e.to_string()));
            return;
        }
        self.viewer.ids.retain(|i| *i != id);
        self.reload(cx);
        if self.viewer.ids.is_empty() {
            self.back(window, cx);
        } else {
            self.show_image(self.viewer.index.min(self.viewer.ids.len() - 1), cx);
        }
    }
    fn show_image(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(&id) = self.viewer.ids.get(index) else {
            return;
        };
        while !self.clips.iter().any(|c| c.id == id) && self.next.is_some() {
            self.load_more(cx);
        }
        let ids = self.clips.iter().map(|c| c.id).collect::<Vec<_>>();
        if !ids.contains(&id) {
            self.status = Some(Status::Error("Image no longer available".into()));
            return;
        }
        self.selection.click(&ids, id, false, false);
        self.status = None;
        let v = &mut self.viewer;
        v.index = index;
        v.zoom = 0.;
        v.pan = Point::default();
        v.drag = None;
        let range = index.saturating_sub(1)..(index + 2).min(v.ids.len());
        v.cache.retain(|k, _| v.ids[range.clone()].contains(k));
        self.view = View::Image {
            id,
            image: v.cache.get(&id).map(|c| c.0.clone()),
            caption: v.cache.get(&id).map(|c| c.1.clone()).unwrap_or_default(),
        };
        v.thumbs.clear();
        let start = index.saturating_sub(2).min(v.ids.len().saturating_sub(5));
        for i in start..(start + 5).min(v.ids.len()) {
            if let Ok(data) = self.store.borrow().thumbnail(v.ids[i])
                && !data.is_empty()
            {
                v.thumbs.push((i, png(data)));
            }
        }
        for i in std::iter::once(index).chain(range) {
            let key = v.ids[i];
            if v.cache.contains_key(&key) || !v.loading.insert(key) {
                continue;
            }
            let task = cx.background_spawn(async move {
                let c = platform::locations::load_clip(key)?;
                let info = format!(
                    "{} · {} · {} · {}",
                    c.text,
                    size_label(c.payload.len() as u64),
                    c.source,
                    c.age()
                );
                Ok::<_, String>((png(c.payload), info))
            });
            cx.spawn(async move |this, cx| {
                let data = task.await;
                let _ = this.update(cx, |this, cx| {
                    let v = &mut this.viewer;
                    v.loading.remove(&key);
                    if !v.ids[v.index.saturating_sub(1)..(v.index + 2).min(v.ids.len())]
                        .contains(&key)
                    {
                        return;
                    }
                    if let Ok(pair) = &data {
                        v.cache.insert(key, pair.clone());
                    }
                    if let View::Image { id, image, caption } = &mut this.view
                        && *id == key
                    {
                        match data {
                            Ok((pic, label)) => {
                                *image = Some(pic);
                                *caption = label;
                            }
                            Err(e) => this.status = Some(Status::Error(e)),
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }
    pub(super) fn image_screen(
        &self,
        id: i64,
        image: Option<Arc<Image>>,
        caption: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let v = &self.viewer;
        if let Some(editor) = &v.editor {
            return self.markup(editor, cx);
        }
        let actions = vec![
            self.act(
                id,
                IconName::ExternalLink,
                "Open",
                Command::OpenExternal,
                false,
                cx,
            ),
            self.act(
                id,
                IconName::FolderOpen,
                "Folder",
                Command::OpenLocation,
                false,
                cx,
            ),
            self.act(
                id,
                IconName::ClipboardPaste,
                "Paste",
                Command::Paste(false),
                true,
                cx,
            ),
        ];
        let mut well = div()
            .id("photo")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(p.well)
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                if e.modifiers.control {
                    let v = &mut this.viewer;
                    let dir = f32::from(e.delta.pixel_delta(px(24.)).y);
                    let scale = if v.zoom == 0. { 1. } else { v.zoom };
                    v.zoom = (scale * if dir > 0. { 1.2 } else { 1. / 1.2 }).clamp(0.05, 8.);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    let v = &mut this.viewer;
                    if e.click_count == 2 {
                        v.zoom = if v.zoom == 0. { 1. } else { 0. };
                        v.pan = Point::default();
                        cx.notify();
                    }
                    v.drag = Some(e.position);
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let v = &mut this.viewer;
                if e.pressed_button == Some(MouseButton::Left)
                    && v.zoom > 0.
                    && let Some(at) = v.drag.replace(e.position)
                {
                    v.pan += e.position - at;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.viewer.drag = None),
            );
        if let Some(pic) = image {
            let mut el = img(pic).size_full().object_fit(ObjectFit::Contain);
            if v.zoom > 0.
                && let Some((w, h)) = caption.split(" · ").next().and_then(|s| s.split_once('×'))
                && let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>())
            {
                let factor = v.zoom / window.scale_factor();
                let (w, h) = (px(w * factor), px(h * factor));
                el = el
                    .absolute()
                    .w(w)
                    .h(h)
                    .left(relative(0.5))
                    .top(relative(0.5))
                    .ml(v.pan.x - w / 2.)
                    .mt(v.pan.y - h / 2.);
            }
            well = well.child(el);
        } else {
            well = well.child("Loading…");
        }
        let strip = div()
            .flex()
            .gap(S1)
            .justify_center()
            .children(v.thumbs.iter().map(|(ix, t)| {
                let i = *ix;
                div()
                    .id(("thumb", i))
                    .cursor_pointer()
                    .w(px(48.))
                    .h(px(38.))
                    .rounded(px(5.))
                    .overflow_hidden()
                    .border_2()
                    .border_color(if i == v.index { p.accent } else { p.hairline })
                    .child(img(t.clone()).size_full().object_fit(ObjectFit::Contain))
                    .on_click(cx.listener(move |this, _, _, cx| this.show_image(i, cx)))
            }));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(S2)
            .child(self.bar(
                format!("{} / {}", v.index + 1, v.ids.len()).into(),
                None,
                actions,
                cx,
            ))
            .child(well)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap(S1)
                    .child(strip)
                    .child(
                        super::widgets::button("edit-photo", None, "Edit", false, p)
                            .on_click(cx.listener(|this, _, _, cx| this.begin_markup(cx))),
                    )
                    .child(
                        super::widgets::icon_button(
                            "ocr",
                            IconName::TextAlignStart,
                            "Copy text from image · Ctrl+Shift+C",
                            px(30.),
                            p,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.command(id, Command::CopyText, window, cx)
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .px(S2)
                    .pb(S2)
                    .text_size(META)
                    .text_color(p.muted)
                    .truncate()
                    .child(caption),
            )
            .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::Viewer;
    #[test]
    fn stops_at_both_ends() {
        let mut v = Viewer {
            ids: vec![9, 4, 1],
            ..Default::default()
        };
        assert_eq!(v.adjacent(false), None);
        assert_eq!(v.adjacent(true), Some(1));
        v.index = 2;
        assert_eq!(v.adjacent(true), None);
        assert_eq!(v.adjacent(false), Some(1));
    }
}
