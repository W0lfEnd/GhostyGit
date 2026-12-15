#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod diff_settings_ui;
mod diff_view;
mod force_ui;
mod input;
mod markdown_image;
mod merge_ui;
mod modal;
mod progress_ui;
mod push_ui;
mod rebase_ui;
mod rejected_ui;
mod remote_ui;
mod scrollbar;
mod search_widgets;
mod ui;
mod unstash_ui;
mod working_editor_ui;
use rustgit_client::worker;

use gpui::{prelude::*, *};
use std::{borrow::Cow, path::PathBuf};

struct Diagnostics;
impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn
    }
    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            rustgit_client::diagnostic!("{}: {}", record.level(), record.args());
        }
    }
    fn flush(&self) {}
}
static DIAGNOSTICS: Diagnostics = Diagnostics;

pub(crate) fn open_client_window(
    repository: Option<PathBuf>,
    cx: &mut App,
) -> Result<WindowHandle<ui::Client>> {
    let bounds = Bounds::centered(None, size(px(1583.), px(919.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("GhostyGit".into()),
                appears_transparent: true,
                ..Default::default()
            }),
            window_min_size: Some(size(px(800.), px(620.))),
            ..Default::default()
        },
        |window, cx| {
            cx.new(|cx| {
                let restore = repository.is_none();
                let mut client = ui::Client::new(repository, window, cx);
                if restore {
                    client.restore_recent(cx);
                }
                client
            })
        },
    )
}

fn main() {
    let _ = log::set_logger(&DIAGNOSTICS);
    log::set_max_level(log::LevelFilter::Warn);
    #[cfg(feature = "native-tests")]
    if std::env::var_os("RUSTGIT_TEST_CLIPBOARD_FILE").is_some() {
        rustgit_client::diagnostic!(
            "CLIPBOARD test_provider=enabled gpui_test_support={}",
            cfg!(feature = "ui-tests")
        );
    }
    let repository = std::env::args_os().nth(1).map(PathBuf::from);
    Application::new()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            cx.text_system()
                .add_fonts(vec![
                    Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.otf")),
                    Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.otf")),
                    Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf")),
                    Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf")),
                ])
                .expect("load reference fonts");
            input::bind_keys(cx);
            ui::bind_keys(cx);
            progress_ui::bind_keys(cx);
            push_ui::bind_keys(cx);
            remote_ui::bind_keys(cx);
            force_ui::bind_keys(cx);
            merge_ui::bind_keys(cx);
            rejected_ui::bind_keys(cx);
            rebase_ui::bind_keys(cx);
            unstash_ui::bind_keys(cx);
            open_client_window(repository, cx).expect("open Git client");
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}
