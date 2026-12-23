mod crypto;
mod database;
mod http;
mod install;
mod job;
mod manifest;
mod native;
mod stage;

pub use install::{bootstrap, incoming, ready};
pub use native::error_dialog;
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
pub struct Release {
    pub manifest: manifest::Manifest,
    bytes: Vec<u8>,
    signature: Vec<u8>,
}
#[derive(Clone)]
pub enum State {
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading(u64, u64),
    Ready(stage::Stage),
    Installing,
    Restarting,
    Message(String),
    Error(String),
}
impl State {
    pub fn busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading(..) | Self::Installing | Self::Restarting
        )
    }
    pub fn offered(&self) -> bool {
        matches!(self, Self::Available(_) | Self::Ready(_))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Quick,
    Check(bool),
    Download,
    Install,
}
pub type Shared = Rc<RefCell<State>>;
pub type SendAction = Rc<dyn Fn(Action)>;
type Work =
    Box<dyn FnOnce(async_channel::Sender<crate::platform::Event>) -> Result<State, String> + Send>;
pub struct Controller {
    pub state: Shared,
    quick: bool,
}
fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn save_result(message: &str) {
    if let Ok(dir) = stage::root() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("last-result.txt"), message);
    }
}
impl Controller {
    pub fn new() -> Self {
        let state = if incoming() {
            State::Message(format!("Updated to Clipdeck {}", env!("CARGO_PKG_VERSION")))
        } else {
            stage::root()
                .ok()
                .and_then(|p| std::fs::read_to_string(p.join("last-result.txt")).ok())
                .filter(|s| s.len() < 8192)
                .map(|message| {
                    if message.starts_with("Update failed") {
                        State::Error(message)
                    } else {
                        State::Message(message)
                    }
                })
                .unwrap_or(State::Idle)
        };
        Self {
            state: Rc::new(RefCell::new(state)),
            quick: false,
        }
    }
    // Only an explicit "Update and restart" may continue past a check.
    // Consume the request on failure or completion so it cannot leak to a later daily check.
    fn next(&mut self, requested: bool) -> Option<Action> {
        self.quick |= requested;
        if !self.quick {
            return None;
        }
        match &*self.state.borrow() {
            State::Checking | State::Downloading(..) => None,
            State::Available(_) => Some(Action::Download),
            State::Ready(_) => {
                self.quick = false;
                Some(Action::Install)
            }
            State::Idle | State::Current | State::Message(_) | State::Error(_) if requested => {
                Some(Action::Check(true))
            }
            _ => {
                self.quick = false;
                None
            }
        }
    }
    pub fn receive(
        &mut self,
        state: State,
        sender: &async_channel::Sender<crate::platform::Event>,
    ) {
        *self.state.borrow_mut() = state;
        if let Some(action) = self.next(false) {
            self.handle(action, sender);
        }
    }
    pub fn handle(
        &mut self,
        action: Action,
        sender: &async_channel::Sender<crate::platform::Event>,
    ) {
        if action == Action::Quick {
            if let Some(action) = self.next(true) {
                self.handle(action, sender);
            }
            return;
        }
        if self.state.borrow().busy() {
            return;
        }
        let (next, work): (State, Work) = match action {
            Action::Quick => unreachable!(),
            Action::Check(manual) => {
                if !manual {
                    if !crate::config::Config::load().is_ok_and(|c| c.check_updates) {
                        return;
                    }
                    let last = stage::root()
                        .ok()
                        .and_then(|p| std::fs::read_to_string(p.join("last-check")).ok())
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                    if epoch().saturating_sub(last) < 86_400 {
                        return;
                    }
                }
                (
                    State::Checking,
                    Box::new(|_| {
                        let root = stage::root()?;
                        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
                        std::fs::write(root.join("last-check"), epoch().to_string())
                            .map_err(|e| e.to_string())?;
                        let base = "https://github.com/HenkDz/clipdeck/releases/latest/download/clipdeck-update.toml";
                        let bytes = http::bytes(base, 16_384)?;
                        let signature = http::bytes(&format!("{base}.sig"), 64)?;
                        let manifest = manifest::Manifest::verified(&bytes, &signature)?;
                        let current = env!("CARGO_PKG_VERSION").parse::<manifest::Version>()?;
                        Ok(if manifest.version > current {
                            State::Available(Release {
                                manifest,
                                bytes,
                                signature,
                            })
                        } else {
                            State::Current
                        })
                    }),
                )
            }
            Action::Download => {
                let State::Available(release) = &*self.state.borrow() else {
                    return;
                };
                let release = release.clone();
                let size = release.manifest.size;
                (
                    State::Downloading(0, size),
                    Box::new(move |sender| {
                        let mut last = std::time::Instant::now();
                        stage::Stage::download(release, |done| {
                            if last.elapsed() > Duration::from_millis(100) || done == size {
                                let _ = sender.send_blocking(crate::platform::Event::UpdateState(
                                    State::Downloading(done, size),
                                ));
                                last = std::time::Instant::now();
                            }
                        })
                        .map(State::Ready)
                    }),
                )
            }
            Action::Install => {
                let State::Ready(stage) = &*self.state.borrow() else {
                    return;
                };
                let stage = stage.clone();
                (
                    State::Installing,
                    Box::new(move |_| {
                        install::start(stage)?;
                        Ok(State::Restarting)
                    }),
                )
            }
        };
        *self.state.borrow_mut() = next;
        let sender = sender.clone();
        std::thread::spawn(move || {
            let state = work(sender.clone()).unwrap_or_else(State::Error);
            let _ = sender.send_blocking(crate::platform::Event::UpdateState(state));
        });
    }
}
pub fn schedule(sender: async_channel::Sender<crate::platform::Event>) {
    std::thread::spawn(move || {
        loop {
            if sender
                .send_blocking(crate::platform::Event::Update(Action::Check(false)))
                .is_err()
            {
                break;
            }
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
}

#[cfg(test)]
mod quick_tests {
    use super::*;
    fn controller(state: State) -> Controller {
        Controller {
            state: Rc::new(RefCell::new(state)),
            quick: false,
        }
    }
    fn release() -> Release {
        Release {
            manifest: manifest::Manifest {
                version: "1.0.0".parse().unwrap(),
                size: 42,
                hash: String::new(),
                schema: 5,
                notes: String::new(),
            },
            bytes: vec![],
            signature: vec![],
        }
    }
    #[test]
    fn explicit_update_follows_check_download_and_verification() {
        let mut c = controller(State::Idle);
        assert_eq!(c.next(true), Some(Action::Check(true)));
        *c.state.borrow_mut() = State::Checking;
        assert_eq!(c.next(true), None);
        *c.state.borrow_mut() = State::Available(release());
        assert_eq!(c.next(false), Some(Action::Download));
        *c.state.borrow_mut() = State::Downloading(21, 42);
        assert_eq!(c.next(false), None);
        *c.state.borrow_mut() = State::Ready(stage::Stage {
            dir: Default::default(),
            release: release(),
        });
        assert_eq!(c.next(false), Some(Action::Install));
        assert_eq!(c.next(false), None);
    }
    #[test]
    fn passive_checks_never_install_and_errors_clear_intent() {
        for end in [State::Current, State::Error("checksum failed".into())] {
            let mut c = controller(State::Available(release()));
            assert_eq!(c.next(false), None);
            assert_eq!(c.next(true), Some(Action::Download));
            *c.state.borrow_mut() = end;
            assert_eq!(c.next(false), None);
            *c.state.borrow_mut() = State::Available(release());
            assert_eq!(c.next(false), None);
        }
    }
}
