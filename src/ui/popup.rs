use super::commands::Command;
use crate::{
    clip::Clip,
    config::{Config, Density},
    files::Kind,
    platform::{self, Clipboard, Target},
    store::Store,
};
use gpui::*;
use gpui_component::{
    input::{InputEvent, InputState, TextareaState},
    menu::PopupMenu,
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, atomic::AtomicBool},
};

/// Re-registers the global shortcut; errors when another app owns it.
pub type SetHotkey = Rc<dyn Fn(&str) -> Result<(), String>>;

/// App-wide state the popup reads or changes.
pub struct Hooks {
    pub toggle_sequence: Rc<dyn Fn(bool) -> Result<(), String>>,
    pub paused: Arc<AtomicBool>,
    pub set_hotkey: SetHotkey,
    pub updates: crate::update::Shared,
    pub update_action: crate::update::SendAction,
}

pub(super) const FILTERS: [&str; 6] = ["All", "Links", "Images", "Text", "Files", "Pinned"];

const PAGE_SIZE: usize = 100;

pub(super) enum View {
    List,
    Text {
        id: i64,
        text: Option<String>,
    },
    Image {
        id: i64,
        image: Option<Arc<Image>>,
        caption: String,
    },
    Gallery(Gallery),
    Edit {
        id: i64,
        editor: Entity<TextareaState>,
    },
    Details {
        id: i64,
        rows: Vec<(&'static str, String)>,
    },
    Settings(super::settings::Settings),
    Sequence,
    Collections(super::collections::Panel),
}

pub(super) struct Gallery {
    pub id: i64,
    pub files: Vec<GalleryFile>,
    pub selected: usize,
    /// Showing the selected file's large preview instead of the grid.
    pub open: bool,
    /// A one-file clip opens straight into its preview; going back returns to the list.
    pub single: bool,
}

pub(super) struct GalleryFile {
    pub path: String,
    pub kind: Kind,
    /// None until the background check has run.
    pub missing: Option<bool>,
    pub thumb: Option<Arc<Image>>,
    pub large: Option<Arc<Image>>,
    pub caption: Option<String>,
}

pub(super) enum Status {
    Info(String),
    Error(String),
}

pub(super) struct Menu {
    pub entity: Entity<PopupMenu>,
    pub position: Point<Pixels>,
    pub corner: Anchor,
}

pub struct Popup {
    pub(super) toggle_sequence: Rc<dyn Fn(bool) -> Result<(), String>>,
    pub(super) sequence: super::sequence::Queue,
    pub(super) viewer: super::viewer::Viewer,
    pub(super) view: View,
    pub(super) history: Vec<View>,
    pub(super) next: Option<crate::store::Cursor>,
    pending: bool,
    pub(super) store: Rc<RefCell<Store>>,
    pub(super) input: Entity<InputState>,
    pub(super) focus: FocusHandle,
    pub(super) clips: Vec<Clip>,
    pub(super) items: Vec<Option<usize>>,
    pub(super) selection: super::selection::Selection,
    pub(super) filter: usize,
    pub(super) list: ListState,
    pub(super) gallery_scroll: ScrollHandle,
    pub(super) clipboard: Clipboard,
    pub(super) target: Target,
    pub(super) config: Config,
    pub(super) status: Option<Status>,
    pub(super) menu: Option<Menu>,
    pub(super) paused: Arc<AtomicBool>,
    pub(super) set_hotkey: SetHotkey,
    pub(super) updates: crate::update::Shared,
    pub(super) update_action: crate::update::SendAction,
    /// A left press on a clip (and gallery file) that becomes a drag once the mouse moves.
    pub(super) press: Option<(i64, Option<usize>, Point<Pixels>)>,
    _subscriptions: Vec<Subscription>,
}

impl Popup {
    pub fn new(
        store: Rc<RefCell<Store>>,
        clipboard: Clipboard,
        target: Target,
        hooks: Hooks,
        config: Config,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search your clipboard"));
        let change = cx.subscribe_in(&input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.selection = Default::default();
                this.first_page(cx);
            }
        });
        let theme = cx.observe_window_appearance(window, |_, window, cx| {
            super::sync_theme(Some(window), cx);
        });
        Self {
            viewer: Default::default(),
            view: View::List,
            history: vec![],
            next: None,
            pending: false,
            store,
            input,
            focus: cx.focus_handle(),
            clips: vec![],
            items: vec![],
            selection: Default::default(),
            filter: 0,
            list: ListState::new(0, ListAlignment::Top, px(120.)),
            gallery_scroll: ScrollHandle::new(),
            clipboard,
            target,
            config,
            status: None,
            menu: None,
            paused: hooks.paused,
            set_hotkey: hooks.set_hotkey,
            toggle_sequence: hooks.toggle_sequence,
            sequence: Default::default(),
            updates: hooks.updates,
            update_action: hooks.update_action,
            press: None,
            _subscriptions: vec![change, theme],
        }
    }
    pub fn reopen(
        &mut self,
        target: Target,
        mouse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use super::mode::OpenAction;
        match OpenAction::for_popup(mouse, platform::visible(window)) {
            OpenAction::Hide => {
                platform::hide_popup(window);
                return;
            }
            OpenAction::Activate => {
                self.activate(window, cx);
                if matches!(self.view, View::List) {
                    self.input.update(cx, |s, cx| s.focus(window, cx));
                }
                return;
            }
            OpenAction::Search => {}
        }
        if !target.is_app() {
            self.target = target;
        }
        self.selection = Default::default();
        self.filter = 0;
        if matches!(self.status, Some(Status::Info(_))) {
            self.status = None;
        }
        self.view = View::List;
        self.viewer = Default::default();
        self.sequence.discard_draft();
        self.history.clear();
        self.menu = None;
        if !self.input.read(cx).value().is_empty() {
            self.input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.first_page(cx);
        platform::configure_popup(window);
        platform::show_popup(window);
        self.input.update(cx, |s, cx| s.focus(window, cx));
        // Avoid GPUI's deferred initial placement and activation if Windows
        // already granted the popup foreground focus on ShowWindow.
        if !Target::capture().is_app() {
            window.activate_window();
            cx.spawn_in(window, async move |_, cx| {
                let _ = cx.update(|window, _| platform::configure_popup(window));
            })
            .detach();
        }
    }
    /// Activates without letting GPUI's pending first placement move the popup.
    pub(super) fn activate(&self, window: &mut Window, cx: &mut Context<Self>) {
        let rect = platform::rect(window);
        window.activate_window();
        if let Some(rect) = rect {
            cx.spawn_in(window, async move |_, cx| {
                let _ = cx.update(|window, _| platform::set_rect(window, rect));
            })
            .detach();
        }
    }
    pub fn refresh_search(&mut self, cx: &mut Context<Self>) {
        if matches!(self.view, View::List) && !self.input.read(cx).value().is_empty() {
            self.reload(cx);
        }
    }
    fn first_page(&mut self, cx: &mut Context<Self>) {
        self.clips.clear();
        self.reload(cx);
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let scroll = (!matches!(self.view, View::List)).then(|| self.list.logical_scroll_top());
        // Keep the loaded range when a preview closes or a background capture arrives.
        let limit = self.clips.len().max(PAGE_SIZE);
        self.next = None;
        self.pending = false;
        let result =
            self.store
                .borrow()
                .page(&self.input.read(cx).value(), self.filter, None, limit);
        self.clips.clear();
        self.items.clear();
        match result {
            Ok(page) => self.append(page),
            Err(error) => self.status = Some(Status::Error(error.to_string())),
        }
        self.selection
            .sync(&self.clips.iter().map(|c| c.id).collect::<Vec<_>>());
        self.list.reset(self.items.len());
        if let Some(scroll) = scroll {
            self.list.scroll_to(scroll);
        }
        cx.notify();
    }

    fn append(&mut self, page: crate::store::Page) {
        self.next = page.next;
        let mut section = self.clips.last().map(Clip::section);
        for clip in page.clips {
            if section != Some(clip.section()) {
                section = Some(clip.section());
                self.items.push(None);
            }
            self.items.push(Some(self.clips.len()));
            self.clips.push(clip);
        }
    }

    // A GPUI list borrows its state during row layout. Splice only after layout.
    pub(super) fn prefetch(&mut self, ix: usize, window: &Window, cx: &mut Context<Self>) {
        if self.pending || self.next.is_none() || ix + 12 < self.items.len() {
            return;
        }
        self.pending = true;
        cx.defer_in(window, |this, _, cx| {
            if this.pending {
                this.load_more(cx);
            }
        });
    }

    pub(super) fn load_more(&mut self, cx: &mut Context<Self>) {
        self.pending = false;
        let Some(cursor) = self.next else { return };
        let result = self.store.borrow().page(
            &self.input.read(cx).value(),
            self.filter,
            Some(cursor),
            PAGE_SIZE,
        );
        match result {
            Ok(page) => {
                let old = self.items.len();
                self.append(page);
                self.list.splice(old..old, self.items.len() - old);
            }
            Err(error) => {
                self.next = None;
                self.status = Some(Status::Error(error.to_string()));
            }
        }
        cx.notify();
    }

    pub(super) fn set_filter(&mut self, filter: usize, cx: &mut Context<Self>) {
        self.filter = filter % FILTERS.len();
        self.selection = Default::default();
        self.first_page(cx);
    }
    pub(super) fn cycle_filter(
        &mut self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.view, View::List)
            || !self.input.read(cx).focus_handle(cx).is_focused(window)
        {
            return;
        }
        let n = FILTERS.len();
        self.set_filter(self.filter + if backwards { n - 1 } else { 1 }, cx);
        cx.stop_propagation();
    }
    pub(super) fn toggle_density(&mut self, cx: &mut Context<Self>) {
        self.config.density = self.config.density.toggled();
        let value = format!("\"{}\"", self.config.density.name());
        if let Err(error) = Config::save(&[("density", value)]) {
            self.status = Some(Status::Error(format!("Settings not saved: {error}")));
        }
        self.reload(cx);
    }
    pub(super) fn toggle_keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keep = !self.config.keep_open;
        self.config.keep_open = keep;
        platform::set_keep(keep);
        if keep {
            // Remember where it is now, so the next open comes back here.
            platform::save_bounds(window);
        }
        if let Err(error) = Config::save(&[("keep_open", keep.to_string())]) {
            self.status = Some(Status::Error(format!("Settings not saved: {error}")));
        }
        cx.notify();
    }
    pub(super) fn compact(&self) -> bool {
        self.config.density == Density::Compact
    }
    /// Returns to the previous screen, keeping its state and focus.
    pub(super) fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scroll = self.list.logical_scroll_top();
        let image = matches!(self.view, View::Image { .. });
        if image && self.viewer.editor.take().is_some() {
            cx.notify();
            return;
        }
        if matches!(self.view, View::Sequence) {
            self.sequence.discard_draft();
        }
        self.view.back(&mut self.history);
        if image {
            self.viewer = Default::default();
        }
        if let View::Gallery(g) = &self.view {
            self.gallery_scroll.scroll_to_item(g.selected);
        }
        match &self.view {
            View::List => self.input.update(cx, |s, cx| s.focus(window, cx)),
            View::Edit { editor, .. } => editor.update(cx, |s, cx| s.focus(window, cx)),
            _ => self.focus.focus(window, cx),
        }
        self.reload(cx);
        self.list.scroll_to(scroll);
        if image
            && let Some(ix) = self
                .items
                .iter()
                .position(|i| i.is_some_and(|ix| Some(self.clips[ix].id) == self.selection.focus))
        {
            self.list.scroll_to_reveal_item(ix);
        }
    }
    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu.is_some() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let ctrl = mods.control && !mods.alt;
        if self.viewer.editor.is_some() && matches!(self.view, View::Image { .. }) {
            match key {
                "escape" => self.back(window, cx),
                "c" if ctrl => self.export_edit(false, window, cx),
                "enter" => self.export_edit(true, window, cx),
                "z" if ctrl => self.undo_edit(cx),
                _ => {}
            }
            cx.stop_propagation();
            return;
        }
        let handled = match &mut self.view {
            View::List => {
                // A header drag ends outside GPUI, leaving focus on the root.
                if !self.input.read(cx).focus_handle(cx).is_focused(window)
                    && !self.focus.is_focused(window)
                {
                    return;
                }
                self.list_key(key, mods, window, cx)
            }
            View::Edit { .. } => match key {
                "escape" => {
                    self.back(window, cx);
                    true
                }
                "s" if ctrl => {
                    self.save_edit(window, cx);
                    true
                }
                _ => false,
            },
            View::Image { .. } if matches!(key, "left" | "right" | "delete") => {
                match key {
                    "delete" => self.remove_image(window, cx),
                    _ => self.step_image(key == "right", cx),
                }
                true
            }
            View::Image { id, .. } if ctrl && mods.shift && key == "c" => {
                let id = *id;
                self.command(id, Command::CopyText, window, cx);
                true
            }
            View::Text { id, .. } | View::Image { id, .. } => {
                let id = *id;
                match key {
                    "escape" | "space" => {
                        self.back(window, cx);
                        true
                    }
                    "enter" => {
                        self.command(id, Command::Paste(mods.shift), window, cx);
                        true
                    }
                    "c" if ctrl => {
                        self.command(id, Command::Copy, window, cx);
                        true
                    }
                    _ => false,
                }
            }
            View::Sequence => match key {
                "escape" => {
                    self.back(window, cx);
                    true
                }
                "enter" if !event.is_held => {
                    self.start_sequence(window, cx);
                    true
                }
                _ => false,
            },
            View::Collections(_) => match key {
                "escape" => {
                    self.back(window, cx);
                    true
                }
                "enter" => {
                    self.save_group(window, cx);
                    true
                }
                _ => false,
            },
            View::Settings(_) => self.settings_key(event, window, cx),
            View::Details { .. } => {
                if key == "escape" {
                    self.back(window, cx);
                }
                key == "escape"
            }
            View::Gallery(g) => {
                let (id, count, columns) = (g.id, g.files.len(), super::views::columns(window));
                let old = g.selected;
                match key {
                    "escape" => {
                        self.back(window, cx);
                        return cx.stop_propagation();
                    }
                    "space" => g.open = !g.open || g.single,
                    "left" => g.selected = g.selected.saturating_sub(1),
                    "right" => g.selected = (g.selected + 1).min(count.saturating_sub(1)),
                    "up" if !g.open => g.selected = g.selected.saturating_sub(columns),
                    "down" if !g.open => {
                        g.selected = (g.selected + columns).min(count.saturating_sub(1))
                    }
                    "enter" => {
                        let file = g.selected;
                        self.command(id, Command::PasteFile(file), window, cx);
                        return cx.stop_propagation();
                    }
                    _ => return,
                }
                if g.selected != old || g.open {
                    let ix = g.selected;
                    self.gallery_scroll.scroll_to_item(ix);
                    self.load_gallery_detail(ix, cx);
                }
                true
            }
        };
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }
    fn list_key(
        &mut self,
        key: &str,
        mods: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if key == "down" && self.clips.last().map(|c| c.id) == self.selection.focus {
            self.load_more(cx);
        }
        let empty = self.input.read(cx).value().is_empty();
        match key {
            "escape" => platform::hide_popup(window),
            "tab" => self.set_filter(self.filter + if mods.shift { 5 } else { 1 }, cx),
            "1" | "2" | "3" | "4" | "5" | "6" if mods.control => {
                self.set_filter(key.parse::<usize>().unwrap() - 1, cx)
            }
            "d" if mods.control && !mods.alt && !mods.shift => self.toggle_density(cx),
            "q" if mods.control && mods.shift => self.open_sequence(window, cx),
            "k" if mods.control && mods.shift => self.collections(None, window, cx),
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" if mods.alt && !mods.control => {
                let groups = self.store.borrow().groups().unwrap_or_default();
                if let Some(group) = groups.get(key.parse::<usize>().unwrap() - 1) {
                    self.browse_group(&group.name, window, cx);
                }
            }
            "," if mods.control => self.open_settings(window, cx),
            "up" | "down" => self.selection.navigate(
                &self.clips.iter().map(|c| c.id).collect::<Vec<_>>(),
                key == "down",
                mods.shift,
                mods.control,
            ),
            "enter" => self.selected_command(Command::Paste(mods.shift), window, cx),
            "c" if mods.control && !mods.shift && !mods.alt => {
                self.selected_command(Command::Copy, window, cx)
            }
            "space" if empty => self.selected_command(Command::Preview, window, cx),
            "p" if mods.control => self.selected_command(Command::Pin, window, cx),
            "delete" => self.selected_command(Command::Delete, window, cx),
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
                if !mods.control && !mods.alt && empty =>
            {
                let ix = key.parse::<usize>().unwrap() - 1;
                if ix < self.clips.len() {
                    self.selection.click(
                        &self.clips.iter().map(|c| c.id).collect::<Vec<_>>(),
                        self.clips[ix].id,
                        false,
                        false,
                    );
                    self.selected_command(Command::Paste(false), window, cx);
                }
            }
            _ => return false,
        }
        if let Some(ix) = self
            .items
            .iter()
            .position(|i| i.is_some_and(|ix| Some(self.clips[ix].id) == self.selection.focus))
        {
            self.list.scroll_to_reveal_item(ix);
        }
        true
    }
    /// Footer hints for the current view, most important first.
    pub(super) fn hints(&self) -> &'static [(&'static str, &'static str)] {
        match &self.view {
            View::List => &[
                ("Enter", "paste"),
                ("Shift+Enter", "plain text"),
                ("Ctrl+C", "copy"),
                ("Ctrl+P", "pin"),
                ("Del", "delete"),
                ("Ctrl+D", "density"),
                ("Ctrl+,", "settings"),
            ],
            View::Image { .. } if self.viewer.editor.is_some() => {
                &[("Drag", "apply"), ("Ctrl+Z", "undo"), ("Esc", "cancel")]
            }
            View::Image { .. } => &[
                ("← →", "browse"),
                ("Ctrl+wheel", "zoom"),
                ("Del", "delete"),
                ("Esc", "back"),
            ],
            View::Text { .. } => &[("Enter", "paste"), ("Ctrl+C", "copy"), ("Esc", "back")],
            View::Gallery(g) if g.open => &[
                ("Enter", "paste this file"),
                ("← →", "next"),
                ("Esc", "back"),
            ],
            View::Gallery(_) => &[
                ("Enter", "paste file"),
                ("Space", "preview"),
                ("Arrows", "move"),
                ("Esc", "back"),
            ],
            View::Edit { .. } => &[("Ctrl+S", "save"), ("Esc", "cancel")],
            View::Details { .. } => &[("Esc", "back")],
            View::Sequence => &[("Ctrl+Alt+V", "paste next"), ("Esc", "back")],
            View::Collections(_) => &[("Enter", "save"), ("Esc", "back")],
            View::Settings(s) if s.recording => &[("Esc", "cancel recording")],
            View::Settings(_) => &[("Esc", "back")],
        }
    }
    pub(super) fn list_action(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.view, View::List)
            && self.menu.is_none()
            && (self.input.read(cx).focus_handle(cx).is_focused(window)
                || self.focus.is_focused(window))
        {
            self.selected_command(command, window, cx);
            cx.stop_propagation();
        }
    }
}
