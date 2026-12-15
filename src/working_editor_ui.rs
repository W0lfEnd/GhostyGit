use crate::input::{DiffAction, Editor, Scrolled};
use crate::ui::tool_enabled;
use gpui::{prelude::*, *};
use rustgit_client::{diff::compare_blocks, diff_projection::Projection, diff_scroll::Block};
use std::{path::PathBuf, sync::Arc, time::Duration};

pub(crate) struct WorkingEditor {
    pub(crate) path: PathBuf,
    base: Option<Arc<String>>,
    left: Entity<Editor>,
    right: Entity<Editor>,
    revision: u64,
    blocks: Arc<[Block]>,
    difference: usize,
    task: Option<Task<()>>,
}

impl WorkingEditor {
    pub(crate) fn new(
        path: PathBuf,
        base: Option<Arc<String>>,
        file: Entity<Editor>,
        cx: &mut Context<Self>,
    ) -> Self {
        let left = cx.new(|cx| {
            Editor::shared_file(base.clone().unwrap_or_default(), true, cx)
                .with_file_syntax(&path)
                .with_line_numbers()
                .with_scroll_events()
                .with_diff_side(0)
                .with_word_diff()
        });
        let document = file.read(cx).document();
        let right = cx.new(|cx| {
            Editor::from_document(document, cx)
                .with_file_syntax(&path)
                .with_line_numbers()
                .with_scroll_events()
                .with_diff_side(1)
                .with_word_diff()
        });
        if base.is_some() {
            for (editor, peer) in [(&left, &right), (&right, &left)] {
                let peer = peer.downgrade();
                cx.subscribe(editor, move |_, _, event: &Scrolled, cx| {
                    let _ = peer.update(cx, |editor, cx| {
                        editor.sync_scroll(point(editor.scroll_offset().x, event.offset.y), cx);
                    });
                })
                .detach();
            }
            cx.subscribe(&left, |this, _, event: &DiffAction, cx| {
                if this.task.is_some() || this.revision != this.right.read(cx).revision() {
                    return;
                }
                if let Some(block) = this.blocks.get(event.index)
                    && let Some(edit) =
                        this.right
                            .read(cx)
                            .diff_edit(this.left.read(cx), block, event.append)
                {
                    this.right
                        .update(cx, |editor, cx| editor.apply_diff_edit(edit, true, cx));
                }
            })
            .detach();
        }
        cx.observe(&right, |this, editor, cx| {
            if this.revision != editor.read(cx).revision() {
                this.revision = editor.read(cx).revision();
                this.compare(cx);
            }
        })
        .detach();
        let mut view = Self {
            path,
            base,
            left,
            revision: right.read(cx).revision(),
            right,
            blocks: Arc::from([]),
            difference: 0,
            task: None,
        };
        view.compare(cx);
        view
    }

    pub(crate) fn matches(&self, path: &std::path::Path, before: Option<&str>) -> bool {
        self.path == path && self.base.as_ref().map(|text| text.as_str()) == before
    }

    fn compare(&mut self, cx: &mut Context<Self>) {
        let Some(base) = self.base.clone() else {
            self.set_blocks(
                vec![Block {
                    start: [0, 0],
                    end: [0, self.right.read(cx).line_count()],
                }],
                cx,
            );
            return;
        };
        let right = self.right.read(cx).snapshot();
        let revision = self.revision;
        self.left
            .update(cx, |editor, cx| editor.set_diff_actions(false, cx));
        let executor = cx.background_executor().clone();
        self.task = Some(cx.spawn(async move |owner, cx| {
            executor.timer(Duration::from_millis(75)).await;
            let blocks = executor
                .spawn(async move { compare_blocks(&base, &right) })
                .await;
            let _ = owner.update(cx, |this, cx| {
                if this.revision == revision {
                    this.task.take();
                    this.set_blocks(blocks.unwrap_or_default(), cx);
                }
            });
        }));
    }

    fn set_blocks(&mut self, blocks: Vec<Block>, cx: &mut Context<Self>) {
        let initial = self.blocks.is_empty() && self.revision == 0;
        self.blocks = blocks.into();
        self.difference = self.difference.min(self.blocks.len().saturating_sub(1));
        let revisions = [
            self.left.read(cx).revision(),
            self.right.read(cx).revision(),
        ];
        let counts = [
            self.left.read(cx).line_count(),
            self.right.read(cx).line_count(),
        ];
        if self.base.is_some() {
            let [left, right] = Projection::aligned(&self.blocks, counts);
            self.right.update(cx, |editor, cx| {
                editor.set_diff_blocks(
                    self.blocks.clone(),
                    self.left.downgrade(),
                    revisions,
                    false,
                    cx,
                );
                editor.set_projection(Some(Arc::new(right)), cx);
            });
            let offset = self.right.read(cx).scroll_offset().y;
            self.left.update(cx, |editor, cx| {
                editor.set_diff_blocks(
                    self.blocks.clone(),
                    self.right.downgrade(),
                    revisions,
                    true,
                    cx,
                );
                editor.set_projection(Some(Arc::new(left)), cx);
                editor.scroll_after_layout(offset, cx);
            });
            if initial && !self.blocks.is_empty() {
                self.navigate(0, cx);
            }
        } else {
            self.right.update(cx, |editor, cx| {
                editor.set_diff_blocks(
                    self.blocks.clone(),
                    self.left.downgrade(),
                    revisions,
                    false,
                    cx,
                );
            });
        }
        cx.notify();
    }

    fn navigate(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.blocks.is_empty() {
            return;
        }
        self.difference = self
            .difference
            .saturating_add_signed(delta)
            .min(self.blocks.len() - 1);
        if self.base.is_some() {
            self.left.update(cx, |editor, cx| {
                editor.scroll_to_diff_block(self.difference, cx)
            });
        }
        self.right.update(cx, |editor, cx| {
            editor.scroll_to_diff_block(self.difference, cx)
        });
        cx.notify();
    }
}

impl Render for WorkingEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let two = self.base.is_some();
        let label = |side: &str| {
            div()
                .h(px(28.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(4.))
                .border_b_1()
                .border_color(rgb(0x33353b))
                .px(px(8.))
                .text_size(px(12.))
                .overflow_hidden()
                .child(format!("{} ({side})", self.path.display()))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(rgb(0x191a1c))
            .child(
                div()
                    .h(px(36.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .bg(rgb(0x212326))
                    .child(
                        tool_enabled("up", "Previous Difference", two && !self.blocks.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.navigate(-1, cx))),
                    )
                    .child(
                        tool_enabled("down", "Next Difference", two && !self.blocks.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.navigate(1, cx))),
                    )
                    .child(div().flex_1())
                    .child(if self.task.is_some() {
                        "Comparing…".into()
                    } else {
                        format!(
                            "{} difference{}",
                            self.blocks.len(),
                            if self.blocks.len() == 1 { "" } else { "s" }
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(two, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .w_0()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .child(label("Before"))
                                .child(div().flex_1().min_h_0().child(self.left.clone())),
                        )
                        .child(div().w(px(1.)).bg(rgb(0x33353b)))
                    })
                    .child(
                        div()
                            .flex_1()
                            .w_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(label(if two { "After" } else { "Current version" }))
                            .child(div().flex_1().min_h_0().child(self.right.clone())),
                    ),
            )
    }
}
