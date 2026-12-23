use super::{
    Popup,
    popup::{Status, View},
    theme::{META, S2, S3, palette},
    widgets::button,
};
use crate::{platform, store};
use gpui::*;
use std::collections::VecDeque;

struct Item {
    id: i64,
    hash: Vec<u8>,
    label: String,
}
#[derive(Default)]
pub(super) struct Queue {
    items: VecDeque<Item>,
    active: bool,
    busy: bool,
    error: Option<String>,
}
impl Queue {
    pub(super) fn summary(&self) -> Option<String> {
        self.active.then(|| {
            format!(
                "{} · {} remaining · click to manage",
                if self.error.is_some() {
                    "Paste failed"
                } else {
                    "Ctrl+Alt+V"
                },
                self.items.len()
            )
        })
    }
    pub(super) fn discard_draft(&mut self) {
        if !self.active {
            *self = Self::default();
        }
    }
    fn edit(&mut self, i: usize, action: &str) {
        if self.active || i >= self.items.len() {
            return;
        }
        match action {
            "Up" if i > 0 => self.items.swap(i, i - 1),
            "Down" if i + 1 < self.items.len() => self.items.swap(i, i + 1),
            "Remove" => {
                self.items.remove(i);
            }
            _ => {}
        }
    }
    fn begin(&mut self) -> Option<(i64, Vec<u8>)> {
        if self.busy || !self.active {
            return None;
        }
        let item = self.items.front()?;
        self.busy = true;
        Some((item.id, item.hash.clone()))
    }
    fn finish(&mut self, result: Result<(), String>) {
        self.busy = false;
        self.error = result.err();
        if self.error.is_none() {
            self.items.pop_front();
        }
    }
}
impl Popup {
    pub(super) fn open_sequence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.view, View::Sequence) {
            return;
        }
        if !self.sequence.active {
            let db = self.store.borrow();
            let items = self
                .clips
                .iter()
                .filter(|c| self.selection.contains(c.id))
                .map(|c| {
                    let label = format!(
                        "{}  {}",
                        c.kind,
                        c.text
                            .lines()
                            .next()
                            .unwrap_or("")
                            .chars()
                            .take(70)
                            .collect::<String>()
                    );
                    Ok(Item {
                        id: c.id,
                        hash: db.clip_hash(c.id)?,
                        label,
                    })
                })
                .collect::<rusqlite::Result<VecDeque<_>>>();
            match items {
                Ok(items) => {
                    self.sequence = Queue {
                        items,
                        ..Default::default()
                    }
                }
                Err(e) => {
                    self.status = Some(Status::Error(e.to_string()));
                    cx.notify();
                    return;
                }
            }
        }
        self.status = None;
        self.view.open(&mut self.history, View::Sequence);
        self.focus.focus(window, cx);
        cx.notify();
    }
    pub(super) fn start_sequence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sequence.active || self.sequence.items.is_empty() {
            return;
        }
        match (self.toggle_sequence)(true) {
            Err(e) => self.sequence.error = Some(e),
            Ok(()) => {
                self.sequence.active = true;
                self.sequence.error = None;
                self.back(window, cx);
                platform::hide_popup(window);
            }
        }
        cx.notify();
    }
    fn stop_sequence(&mut self) {
        if self.sequence.busy {
            return;
        }
        match (self.toggle_sequence)(false) {
            Ok(()) => self.sequence = Queue::default(),
            Err(e) => self.sequence.error = Some(e),
        }
    }
    pub(crate) fn paste_next(&mut self, target: platform::Target, cx: &mut Context<Self>) {
        if !target.is_current() {
            return;
        }
        let Some((id, hash)) = self.sequence.begin() else {
            return;
        };
        let clipboard = self.clipboard;
        let delay = self.config.paste_delay_ms;
        let task = cx.background_spawn(async move {
            let clip =
                platform::locations::load_clip(id).map_err(|e| format!("Clip unavailable: {e}"))?;
            if store::content_hash(&clip.kind, &clip.payload) != hash {
                return Err("This clip changed. Stop and rebuild the queue.".to_string());
            }
            if !target.is_current() {
                return Err("Destination changed. Try again.".into());
            }
            let written = clipboard
                .write_clips(&[clip], false)
                .map_err(|e| e.to_string())?;
            std::thread::sleep(std::time::Duration::from_millis(delay));
            target
                .paste_current(written.sequence)
                .map_err(|e| e.to_string())?;
            platform::paste_sent(id, hash, false);
            Ok(())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.sequence.finish(result);
                if this.sequence.items.is_empty() {
                    this.stop_sequence()
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn sequence_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let q = &self.sequence;
        let mut controls = div().flex().gap(S2).items_center();
        if q.active {
            if !q.busy {
                controls = controls.child(button("stop-queue", None, "Stop", false, p).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.stop_sequence();
                        if !this.sequence.active {
                            this.back(window, cx)
                        }
                        cx.notify();
                    }),
                ));
            }
        } else if !q.items.is_empty() {
            controls =
                controls
                    .child(button("start-queue", None, "Start", true, p).on_click(
                        cx.listener(|this, _, window, cx| this.start_sequence(window, cx)),
                    ))
                    .child(button("reverse-queue", None, "Reverse", false, p).on_click(
                        cx.listener(|this, _, _, cx| {
                            if !this.sequence.active {
                                this.sequence.items.make_contiguous().reverse();
                                cx.notify();
                            }
                        }),
                    ));
        }
        let rows = q
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let mut row = div().flex().flex_none().items_center().gap(S2).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(format!("{}. {}", i + 1, item.label)),
                );
                if !q.active {
                    for action in ["Up", "Down", "Remove"] {
                        row = row.child(button((action, i), None, action, false, p).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.sequence.edit(i, action);
                                cx.notify();
                            }),
                        ));
                    }
                }
                row
            })
            .collect::<Vec<_>>();
        let hint = if q.busy {
            "Pasting…"
        } else if q.active {
            "Press and release Ctrl+Alt+V in the destination app for each clip."
        } else if q.items.is_empty() {
            "Go back and select clips with Ctrl+click or Shift+click."
        } else {
            "Arrange the clips, then start. Ctrl+Alt+V pastes one clip at a time."
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .text_size(META)
            .child(self.bar(
                "Sequential paste".into(),
                Some(format!("{} remaining", q.items.len())),
                vec![],
                cx,
            ))
            .child(
                div()
                    .p(S3)
                    .flex()
                    .flex_col()
                    .gap(S2)
                    .child(hint)
                    .children(q.error.clone())
                    .child(controls),
            )
            .child(
                div()
                    .id("queue")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .p(S3)
                    .gap(S2)
                    .children(rows),
            )
            .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::{Item, Queue};
    fn queue() -> Queue {
        Queue {
            items: (1..=3)
                .map(|id| Item {
                    id,
                    hash: vec![id as u8],
                    label: String::new(),
                })
                .collect(),
            ..Default::default()
        }
    }
    #[test]
    fn reorder_and_remove_before_start() {
        let mut q = queue();
        q.edit(0, "Up");
        q.edit(2, "Down");
        q.edit(1, "Up");
        q.edit(1, "Remove");
        q.active = true;
        q.edit(0, "Down");
        assert_eq!(q.begin(), Some((2, vec![2])));
        q.finish(Ok(()));
        assert_eq!(q.begin(), Some((3, vec![3])));
        q.finish(Ok(()));
        assert!(q.begin().is_none());
    }
    #[test]
    fn reopening_preserves_only_a_started_queue() {
        let mut q = queue();
        q.active = true;
        q.discard_draft();
        assert_eq!(q.items.len(), 3);
        q.active = false;
        q.discard_draft();
        assert!(q.items.is_empty());
    }
    #[test]
    fn no_overlap_and_retry_failed_paste() {
        let mut q = queue();
        assert!(q.begin().is_none());
        q.active = true;
        let first = q.begin().unwrap();
        assert!(q.begin().is_none());
        q.finish(Err("focus moved".into()));
        assert_eq!(q.begin().unwrap(), first);
        q.finish(Ok(()));
        assert_eq!(q.begin().unwrap().0, 2);
    }
}
