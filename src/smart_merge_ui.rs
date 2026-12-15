use super::*;
use crate::modal::{Ownership, native_handle};
use rustgit_client::branch_merge::{DeleteOffer, Outcome, SmartMerge};

actions!(smart_merge, [Accept, Cancel, Next, Previous]);

pub(super) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("enter", Accept, Some("SmartMerge")),
        KeyBinding::new("escape", Cancel, Some("SmartMerge")),
        KeyBinding::new("tab", Next, Some("SmartMerge")),
        KeyBinding::new("shift-tab", Previous, Some("SmartMerge")),
        KeyBinding::new("space", Accept, Some("SmartMergeButton")),
    ]);
}

impl Client {
    pub(super) fn branch_merge_finished(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        self.status = outcome.message.clone();
        self.operation_feedback = Some((outcome.message.clone().into(), outcome.warning));
        self.notifications.push_back(Notification {
            message: outcome.message,
            deleted: None,
            merge_delete: outcome.delete_offer.map(Arc::new),
        });
        while self.notifications.len() > 30 {
            self.notifications.pop_front();
        }
        self.branch_merge_resume = outcome.resume;
        self.branch_conflicts_pending = outcome.conflicts;
        self.request(Request::Refresh, cx);
    }

    pub(super) fn delete_after_merge(&mut self, offer: Arc<DeleteOffer>, cx: &mut Context<Self>) {
        if self.busy
            || !self
                .repo
                .as_ref()
                .is_some_and(|repo| rustgit_client::navigation::same_path(&repo.root, &offer.root))
        {
            return;
        }
        let previous = self.epoch;
        self.request(Request::DeleteBranch(offer.branch.clone()), cx);
        if self.epoch != previous {
            self.popup = None;
            self.notifications.retain(|notice| {
                !notice
                    .merge_delete
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &offer))
            });
        }
    }

    pub(super) fn open_smart_merge(
        &mut self,
        smart: Box<SmartMerge>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.smart_merge_window.is_some() {
            return;
        }
        if !self
            .repo
            .as_ref()
            .is_some_and(|repo| rustgit_client::navigation::same_path(&repo.root, &smart.plan.root))
        {
            self.report_push_error("The repository changed. Reopen the branch menu.".into(), cx);
            return;
        }
        let parent = native_handle(window);
        let owner = cx.weak_entity();
        let bounds = Bounds::new(
            window.bounds().center() - point(px(350.), px(220.)),
            size(px(700.), px(440.)),
        );
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Git Merge Problem".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(540.), px(320.))),
                is_minimizable: false,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| SmartMergeDialog::new(owner, smart, parent, window, cx)),
        ) {
            Ok(dialog) => self.smart_merge_window = Some(dialog),
            Err(error) => self.report_push_error(format!("Cannot open Smart Merge: {error}"), cx),
        }
    }
}

pub(super) struct SmartMergeDialog {
    ownership: Option<Ownership>,
    owner: WeakEntity<Client>,
    smart: Option<Box<SmartMerge>>,
    approved: bool,
    controls: [FocusHandle; 3],
    scroll: UniformListScrollHandle,
}

impl SmartMergeDialog {
    fn new(
        owner: WeakEntity<Client>,
        smart: Box<SmartMerge>,
        parent: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controls = [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()];
        window.focus(&controls[0]);
        for control in &controls {
            cx.on_focus_in(control, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_focus_out(control, window, |_, _, _, cx| cx.notify())
                .detach();
        }
        cx.on_release(|this, cx| {
            this.ownership.take();
            let owner = this.owner.clone();
            let smart = if this.approved {
                this.smart.take()
            } else {
                None
            };
            cx.defer(move |cx| {
                let _ = owner.update(cx, |client, cx| {
                    client.smart_merge_window = None;
                    client.nav.restore_focus = true;
                    if let Some(smart) = smart {
                        client.request(Request::SmartMerge(smart), cx);
                    } else {
                        client.operation_feedback = Some(("Merge cancelled.".into(), false));
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
            rustgit_client::diagnostic!(
                "SMART_MERGE paths={:?} source={:?} current={:?}",
                smart.paths,
                smart.plan.source.reference,
                smart.plan.current
            );
        }
        Self {
            ownership: Some(Ownership::attach(window, parent)),
            owner,
            smart: Some(smart),
            approved: false,
            controls,
            scroll: UniformListScrollHandle::new(),
        }
    }
    fn accept(&mut self, window: &mut Window) {
        self.approved = !self.controls[2].is_focused(window);
        window.remove_window();
    }
    fn traverse(&self, delta: isize, window: &mut Window) {
        let index = self
            .controls
            .iter()
            .position(|control| control.is_focused(window))
            .unwrap_or(0);
        window.focus(&self.controls[(index as isize + delta).rem_euclid(3) as usize]);
    }
}

impl Render for SmartMergeDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.smart.as_ref().map_or(0, |smart| smart.paths.len());
        div().size_full().relative().flex().flex_col().p(px(20.)).gap(px(14.)).bg(rgb(CHROME)).text_color(rgb(TEXT)).font_family("Inter").text_size(px(13.)).key_context("SmartMerge")
            .on_action(cx.listener(|this,_:&Accept,window,_|this.accept(window)))
            .on_action(cx.listener(|_,_:&Cancel,window,_|window.remove_window()))
            .on_action(cx.listener(|this,_:&Next,window,_|this.traverse(1,window)))
            .on_action(cx.listener(|this,_:&Previous,window,_|this.traverse(-1,window)))
            .child(crate::modal::drag_region())
            .child(div().h(px(24.)).flex_shrink_0().child("Git Merge Problem"))
            .child("Your local changes to the following files would be overwritten by merge.\nGhostyGit can stash the changes, merge and unstash them after that.")
            .child(crate::scrollbar::list_view(uniform_list("smart-merge-paths",count,cx.processor(|this,range:std::ops::Range<usize>,_,_|range.map(|index|div().id(index).w_full().h(px(24.)).px(px(8.)).child(this.smart.as_ref().expect("smart merge").paths[index].to_string_lossy().into_owned())).collect())).flex_1().min_h_0().w_full().bg(rgb(PANEL)).border_1().border_color(rgb(BORDER)).track_focus(&self.controls[0]), &self.scroll))
            .child(div().flex().justify_end().gap(px(8.))
                .child(button("Smart Merge").bg(rgb(0x2f5eb9)).track_focus(&self.controls[1]).key_context("SmartMergeButton").when(self.controls[1].is_focused(window),|view|view.border_color(rgb(0x548af7))).on_click(cx.listener(|this,_,window,_|{this.approved=true;window.remove_window();})))
                .child(button("Don't Merge").track_focus(&self.controls[2]).key_context("SmartMergeButton").when(self.controls[2].is_focused(window),|view|view.border_color(rgb(0x548af7))).on_click(cx.listener(|_,_,window,_|window.remove_window()))))
    }
}
