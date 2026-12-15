use gpui::*;
use rustgit_client::{
    diff_settings::{Place, Preferences},
    persistence::Pending,
};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modes {
    pub aligned: bool,
    pub sync: bool,
    pub collapsed: bool,
}

pub enum Change {
    Align(bool),
    Sync(Place, bool),
    Collapse(Place, bool),
}

struct Shared(Entity<Settings>);
impl Global for Shared {}

pub fn shared(cx: &mut App) -> Entity<Settings> {
    if let Some(settings) = cx.try_global::<Shared>() {
        return settings.0.clone();
    }
    let settings = cx.new(|cx| Settings::new(Preferences::location(), cx));
    cx.set_global(Shared(settings.clone()));
    settings
}

pub struct Settings {
    preferences: Arc<Preferences>,
    sync: [bool; 2],
    path: Option<PathBuf>,
    pending: Arc<Pending<Preferences>>,
    writing: bool,
    dirty: bool,
    pub error: Option<String>,
}
impl Settings {
    fn new(path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let loaded = path.as_ref().map_or_else(
            || Ok(Preferences::default()),
            |path| Preferences::read(path),
        );
        let (preferences, error) = match loaded {
            Ok(value) => (value, None),
            Err(error) => (
                Preferences::default(),
                Some(format!("Cannot load diff settings: {error}")),
            ),
        };
        rustgit_client::diagnostic!(
            "DIFF_SETTINGS loaded aligned={} default_collapsed={} blank_collapsed={} sync_reset=true",
            preferences.aligned,
            preferences.collapsed[0],
            preferences.collapsed[1]
        );
        let preferences = Arc::new(preferences);
        cx.on_app_quit(|this, cx| {
            let path = this.path.clone();
            let pending = this.pending.clone();
            let value = this.preferences.clone();
            let task = cx.background_executor().spawn(async move {
                if let Some(path) = path {
                    pending.flush(&path, value)
                } else {
                    Ok(())
                }
            });
            async move {
                match task.await {
                    Ok(()) => rustgit_client::diagnostic!("DIFF_SETTINGS shutdown_saved"),
                    Err(error) => {
                        rustgit_client::diagnostic!("DIFF_SETTINGS shutdown_error={error}")
                    }
                }
            }
        })
        .detach();
        Self {
            pending: Arc::new(Pending::new(preferences.clone())),
            preferences,
            sync: [true; 2],
            path,
            writing: false,
            dirty: false,
            error,
        }
    }
    pub fn modes(&self, place: Place) -> Modes {
        Modes {
            aligned: self.preferences.aligned,
            sync: self.sync[place.index()],
            collapsed: self.preferences.collapsed[place.index()],
        }
    }
    pub fn change(&mut self, change: Change, cx: &mut Context<Self>) {
        let mut preferences = (*self.preferences).clone();
        match change {
            Change::Align(value) => preferences.aligned = value,
            Change::Collapse(place, value) => preferences.collapsed[place.index()] = value,
            Change::Sync(place, value) => {
                if self.sync[place.index()] == value {
                    return;
                }
                self.sync[place.index()] = value;
                cx.notify();
                return;
            }
        }
        if *self.preferences == preferences {
            return;
        }
        self.preferences = Arc::new(preferences);
        self.pending.advance();
        self.dirty = true;
        self.persist(cx);
        cx.notify();
    }
    fn persist(&mut self, cx: &mut Context<Self>) {
        if self.writing || !self.dirty {
            return;
        }
        self.dirty = false;
        let Some(path) = self.path.clone() else {
            self.error = Some("The application data directory is unavailable.".into());
            return;
        };
        self.writing = true;
        let pending = self.pending.clone();
        let value = self.preferences.clone();
        // Capture a new revision only for this snapshot. A later edit invalidates it.
        let revision = self.pending.advance();
        let task = cx
            .background_executor()
            .spawn(async move { pending.save_if_current(&path, value, revision) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.writing = false;
                match result {
                    Ok(current) => {
                        this.error = None;
                        rustgit_client::diagnostic!(
                            "DIFF_SETTINGS saved revision={} current={}",
                            revision,
                            current
                        );
                    }
                    Err(error) => {
                        this.error = Some(format!("Cannot save diff settings: {error}"));
                        rustgit_client::diagnostic!("DIFF_SETTINGS save_error={error}");
                    }
                }
                this.persist(cx);
                cx.notify();
            });
        })
        .detach();
    }
}
