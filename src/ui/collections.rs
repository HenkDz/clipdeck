use super::{
    Popup,
    popup::{Status, View},
    theme::{META, S1, S2, S3, palette},
    widgets::button,
};
use crate::store::Group;
use gpui::*;
use gpui_component::input::{Input, InputState};
const COLORS: [u32; 7] = [
    0x367ee9, 0x12a58c, 0x9864e8, 0xd65a82, 0xdd8232, 0x78a636, 0x627080,
];
pub(super) struct Panel {
    selected: Vec<i64>,
    groups: Vec<Group>,
    name: Entity<InputState>,
    color: usize,
    edit: Option<i64>,
    confirm: Option<i64>,
}
impl Popup {
    pub(super) fn collections(
        &mut self,
        id: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = id
            .or(self.selection.focus)
            .map(|id| self.action_ids(id))
            .unwrap_or_default();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Collection name"));
        name.update(cx, |s, cx| s.focus(window, cx));
        let groups = self.store.borrow().groups().unwrap_or_default();
        self.view.open(
            &mut self.history,
            View::Collections(Panel {
                selected,
                groups,
                name,
                color: 0,
                edit: None,
                confirm: None,
            }),
        );
        self.status = None;
        cx.notify();
    }
    pub(super) fn browse_group(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.view, View::Collections(_)) {
            self.back(window, cx);
        }
        self.input.update(cx, |s, cx| {
            s.set_value(format!("collection:\"{name}\" "), window, cx);
            s.focus(window, cx);
        });
        self.set_filter(0, cx);
    }
    fn changed_group(&mut self, result: rusqlite::Result<()>, cx: &mut Context<Self>) {
        if let Err(e) = result {
            self.status = Some(Status::Error(format!("Collection change failed: {e}")));
        } else if let View::Collections(g) = &mut self.view {
            g.groups = self.store.borrow().groups().unwrap_or_default();
            g.confirm = None;
            self.status = Some(Status::Info("Collection updated".into()));
        }
        cx.notify();
    }
    pub(super) fn save_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let View::Collections(g) = &mut self.view else {
            return;
        };
        let value = g.name.read(cx).value();
        let name = value.trim();
        if name.is_empty()
            || name.chars().count() > 40
            || name.contains('"')
            || name.chars().any(char::is_control)
        {
            self.status = Some(Status::Error(
                "Use 1–40 characters, without double quotes".into(),
            ));
            cx.notify();
            return;
        }
        let result = self
            .store
            .borrow_mut()
            .group_save(g.edit, name, g.color, &g.selected);
        if result.is_ok() {
            g.edit = None;
            g.name.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.changed_group(result, cx);
    }
    pub(super) fn group_panel(&self, g: &Panel, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let rows = g
            .groups
            .iter()
            .enumerate()
            .map(|(ix, group)| {
                let id = group.id;
                let color = group.color % COLORS.len();
                let name = group.name.clone();
                let edit = name.clone();
                let key = if ix < 9 {
                    format!("Alt+{}", ix + 1)
                } else {
                    String::new()
                };
                let confirm = g.confirm == Some(id);
                let member = |label, add, cx: &mut Context<Self>| {
                    button(label, None, label, false, p).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let View::Collections(g) = &this.view else {
                                return;
                            };
                            let result =
                                this.store.borrow_mut().group_members(id, &g.selected, add);
                            this.changed_group(result, cx);
                        },
                    ))
                };
                div()
                    .id(("group", ix))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(S1)
                    .p(S2)
                    .rounded(px(7.))
                    .bg(p.well)
                    .child(
                        div()
                            .id("browse")
                            .cursor_pointer()
                            .flex()
                            .gap(S2)
                            .items_center()
                            .child(div().size(px(12.)).rounded_full().bg(rgb(COLORS[color])))
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .child(format!("{name}  ·  {}", group.count)),
                            )
                            .child(div().text_color(p.muted).child(key))
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.browse_group(&name, w, cx)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(S1)
                            .children((!g.selected.is_empty()).then(|| member("Add", true, cx)))
                            .children((!g.selected.is_empty()).then(|| member("Remove", false, cx)))
                            .child(
                                button("rename", None, "Edit", false, p).on_click(cx.listener(
                                    move |this, _, w, cx| {
                                        if let View::Collections(g) = &mut this.view {
                                            g.edit = Some(id);
                                            g.color = color;
                                            g.confirm = None;
                                            g.name.update(cx, |s, cx| {
                                                s.set_value(edit.clone(), w, cx);
                                                s.focus(w, cx);
                                            });
                                            cx.notify();
                                        }
                                    },
                                )),
                            )
                            .child(
                                button(
                                    "delete-group",
                                    None,
                                    if confirm {
                                        "Confirm delete"
                                    } else {
                                        "Delete group"
                                    },
                                    false,
                                    p,
                                )
                                .on_click(cx.listener(
                                    move |this, _, w, cx| {
                                        let View::Collections(g) = &mut this.view else {
                                            return;
                                        };
                                        if !confirm {
                                            g.confirm = Some(id);
                                            cx.notify();
                                            return;
                                        }
                                        if g.edit == Some(id) {
                                            g.edit = None;
                                            g.name.update(cx, |s, cx| s.set_value("", w, cx));
                                        }
                                        let result =
                                            this.store.borrow_mut().group_remove(id).map(|_| ());
                                        this.changed_group(result, cx);
                                    },
                                )),
                            ),
                    )
            })
            .collect::<Vec<_>>();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .text_size(META)
            .child(self.bar(
                "Collections".into(),
                Some(format!("{} selected", g.selected.len())),
                vec![],
                cx,
            ))
            .child(
                div()
                    .id("groups")
                    .overflow_y_scroll()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .p(S3)
                    .gap(S2)
                    .child(
                        div()
                            .flex()
                            .gap(S2)
                            .items_center()
                            .child(div().flex_1().min_w_0().child(Input::new(&g.name)))
                            .child(
                                button(
                                    "new-group",
                                    None,
                                    if g.edit.is_some() {
                                        "Save"
                                    } else if g.selected.is_empty() {
                                        "Create"
                                    } else {
                                        "Create + add"
                                    },
                                    true,
                                    p,
                                )
                                .on_click(cx.listener(|this, _, w, cx| this.save_group(w, cx))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(S2)
                            .children(COLORS.into_iter().enumerate().map(|(ix, c)| {
                                div()
                                    .id(("color", ix))
                                    .size(px(21.))
                                    .rounded_full()
                                    .bg(rgb(c))
                                    .border_2()
                                    .border_color(if g.color == ix { p.text } else { p.surface })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let View::Collections(g) = &mut this.view {
                                            g.color = ix;
                                            cx.notify();
                                        }
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .text_color(p.muted)
                            .child("Click a name to browse. Removing a group keeps its clips."),
                    )
                    .children(rows),
            )
            .into_any_element()
    }
}
