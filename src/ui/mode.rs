#[derive(Debug, PartialEq, Eq)]
pub(super) enum OpenAction {
    Search,
    Activate,
    Hide,
}

impl OpenAction {
    pub fn for_popup(from_tray: bool, visible: bool) -> Self {
        match (from_tray, visible) {
            (_, false) => Self::Search,
            (true, true) => Self::Hide,
            (false, true) => Self::Activate,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::OpenAction;
    #[test]
    fn tray_and_hotkey_open_focused_but_only_tray_toggles() {
        assert_eq!(OpenAction::for_popup(true, false), OpenAction::Search);
        assert_eq!(OpenAction::for_popup(false, false), OpenAction::Search);
        assert_eq!(OpenAction::for_popup(true, true), OpenAction::Hide);
        assert_eq!(OpenAction::for_popup(false, true), OpenAction::Activate);
    }
}
