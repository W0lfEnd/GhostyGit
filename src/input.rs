use crate::scrollbar::{ChangeStripes, Scrollbars};
use gpui::prelude::FluentBuilder;
use gpui::*;
use rustgit_client::diff::{
    INLINE_DELETE_COLOR, INLINE_INSERT_COLOR, RowKind, inline_changes, word_changes,
};
use rustgit_client::diff_projection::{Projection, Row as ProjectedRow};
use rustgit_client::diff_scroll::Block;
use rustgit_client::editor_document::{
    Change, Command, Document, Error as DocumentError, HistoryOutcome, Selection,
};
use rustgit_client::editor_fragment::{Fragment, Snapshot as ViewSnapshot, View as DocumentView};
use rustgit_client::editor_navigation as nav;
use rustgit_client::keywords::Language;
use std::{
    cell::{Cell, Ref, RefCell},
    ops::Range,
    rc::{Rc, Weak},
    sync::Arc,
};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) const FILE_FONT: &str = "JetBrains Mono";

#[path = "editor_find_ui.rs"]
mod find_ui;

actions!(
    input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        Paste,
        Copy,
        Cut,
        Newline,
        Undo,
        Redo,
        DocumentStart,
        DocumentEnd,
        SelectDocumentStart,
        SelectDocumentEnd,
        NextWord,
        PreviousWord,
        SelectNextWord,
        SelectPreviousWord,
        DeleteNextWord,
        DeletePreviousWord,
        SelectHome,
        SelectEnd,
        SelectUp,
        SelectDown,
        Indent,
        Unindent
    ]
);

pub fn bind_keys(cx: &mut App) {
    find_ui::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("Editor")),
        KeyBinding::new("delete", Delete, Some("Editor")),
        KeyBinding::new("left", Left, Some("Editor")),
        KeyBinding::new("right", Right, Some("Editor")),
        KeyBinding::new("up", Up, Some("Editor")),
        KeyBinding::new("down", Down, Some("Editor")),
        KeyBinding::new("shift-left", SelectLeft, Some("Editor")),
        KeyBinding::new("shift-right", SelectRight, Some("Editor")),
        KeyBinding::new("ctrl-a", SelectAll, Some("Editor")),
        KeyBinding::new("ctrl-c", Copy, Some("Editor")),
        KeyBinding::new("ctrl-v", Paste, Some("Editor")),
        KeyBinding::new("ctrl-x", Cut, Some("Editor")),
        KeyBinding::new("home", Home, Some("Editor")),
        KeyBinding::new("end", End, Some("Editor")),
        KeyBinding::new("enter", Newline, Some("Editor")),
        KeyBinding::new("ctrl-z", Undo, Some("Editor")),
        KeyBinding::new("ctrl-shift-z", Redo, Some("Editor")),
        KeyBinding::new("ctrl-y", Redo, Some("Editor")),
        KeyBinding::new("ctrl-home", DocumentStart, Some("Editor")),
        KeyBinding::new("ctrl-end", DocumentEnd, Some("Editor")),
        KeyBinding::new("ctrl-shift-home", SelectDocumentStart, Some("Editor")),
        KeyBinding::new("ctrl-shift-end", SelectDocumentEnd, Some("Editor")),
        KeyBinding::new("ctrl-right", NextWord, Some("Editor")),
        KeyBinding::new("ctrl-left", PreviousWord, Some("Editor")),
        KeyBinding::new("ctrl-shift-right", SelectNextWord, Some("Editor")),
        KeyBinding::new("ctrl-shift-left", SelectPreviousWord, Some("Editor")),
        KeyBinding::new("ctrl-delete", DeleteNextWord, Some("Editor")),
        KeyBinding::new("ctrl-backspace", DeletePreviousWord, Some("Editor")),
        KeyBinding::new("shift-home", SelectHome, Some("Editor")),
        KeyBinding::new("shift-end", SelectEnd, Some("Editor")),
        KeyBinding::new("shift-up", SelectUp, Some("Editor")),
        KeyBinding::new("shift-down", SelectDown, Some("Editor")),
        KeyBinding::new("tab", Indent, Some("Editor && !NavigationForm")),
        KeyBinding::new("shift-tab", Unindent, Some("Editor && !NavigationForm")),
    ]);
}

struct SharedDocument {
    state: RefCell<Document>,
    views: RefCell<Vec<WeakEntity<Editor>>>,
    fragments: RefCell<Vec<Weak<RefCell<Fragment>>>>,
    language: Cell<Option<Language>>,
}

#[derive(Clone)]
pub struct DocumentHandle(Rc<SharedDocument>, Option<Rc<RefCell<Fragment>>>, bool);
impl DocumentHandle {
    pub fn language(&self) -> Option<Language> {
        self.0.language.get()
    }
    pub fn same_document(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
    fn new(text: String, limit: usize) -> Self {
        Self::from_shared(Arc::new(text), limit)
    }
    fn from_shared(text: Arc<String>, limit: usize) -> Self {
        Self(
            Rc::new(SharedDocument {
                state: RefCell::new(
                    Document::from_shared(text, limit).expect("bounded editor text"),
                ),
                views: RefCell::new(Vec::new()),
                fragments: RefCell::new(Vec::new()),
                language: Cell::new(None),
            }),
            None,
            false,
        )
    }
    fn range_in(&self, document: &Document) -> Result<Range<usize>, DocumentError> {
        self.1.as_ref().map_or_else(
            || Ok(0..document.text().len()),
            |fragment| fragment.borrow().range(document),
        )
    }
    fn source_range(&self, range: Range<usize>) -> Result<Range<usize>, DocumentError> {
        let document = self.0.state.borrow();
        let view = self.range_in(&document)?;
        if document.text()[view.clone()].get(range.clone()).is_none() {
            return Err(DocumentError::InvalidRange);
        }
        Ok(view.start + range.start..view.start + range.end)
    }
    fn source_selection(&self, selection: &Selection) -> Result<Selection, DocumentError> {
        Ok(Selection::new(
            self.source_range(selection.range.clone())?,
            self.source_range(selection.anchor..selection.anchor)?.start,
        )
        .with_caret(self.source_range(selection.caret..selection.caret)?.start))
    }
    fn local_selection(&self, selection: &Selection) -> Selection {
        let document = self.0.state.borrow();
        self.1.as_ref().map_or_else(
            || selection.clone(),
            |fragment| {
                fragment
                    .borrow()
                    .local_selection(&document, selection)
                    .unwrap_or_else(|_| Selection::caret(0))
            },
        )
    }
    pub fn fragment(&self, local: Range<usize>) -> Result<Self, DocumentError> {
        let range = self.source_range(local)?;
        let fragment = Rc::new(RefCell::new(Fragment::new(&self.0.state.borrow(), range)?));
        let mut fragments = self.0.fragments.borrow_mut();
        fragments.retain(|fragment| fragment.strong_count() > 0);
        fragments.push(Rc::downgrade(&fragment));
        Ok(Self(self.0.clone(), Some(fragment), self.2))
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[gpui::test]
    fn click_counts_select_caret_word_and_line_in_editable_and_read_only_files(
        cx: &mut TestAppContext,
    ) {
        for read_only in [false, true] {
            let text = "first\n  alpha β  \n  omega\nlast";
            let window =
                cx.add_window(|_, cx| Editor::file(text.into(), read_only, cx).with_line_numbers());
            let mut visual = VisualTestContext::from_window(window.into(), cx);
            visual.run_until_parked();
            let (position, row_height) = window
                .update(cx, |editor, _, _| {
                    let (_, _, line) = editor.cached_line(1).unwrap();
                    let bounds = editor.bounds.unwrap();
                    let height = editor.line_height();
                    (
                        point(
                            bounds.left() + line.x_for_index(3),
                            bounds.top() + height * 1.5,
                        ),
                        height,
                    )
                })
                .unwrap();
            for (click_count, expected) in [(1, ""), (2, "alpha"), (3, "  alpha β  \n")] {
                visual.simulate_event(MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    click_count,
                    ..Default::default()
                });
                if click_count == 3 {
                    visual.simulate_mouse_move(
                        position + point(px(2.), px(0.)),
                        MouseButton::Left,
                        Modifiers::default(),
                    );
                }
                window
                    .update(cx, |editor, _, _| {
                        assert_eq!(&editor.text()[editor.selection.clone()], expected);
                    })
                    .unwrap();
                if click_count == 3 {
                    visual.simulate_mouse_move(
                        position + point(px(0.), row_height),
                        MouseButton::Left,
                        Modifiers::default(),
                    );
                    window
                        .update(cx, |editor, _, _| {
                            assert_eq!(
                                &editor.text()[editor.selection.clone()],
                                "  alpha β  \n  omega\n"
                            );
                        })
                        .unwrap();
                }
                visual.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
            }
            window
                .update(cx, |editor, _, _| assert_eq!(&*editor.text(), text))
                .unwrap();
        }
    }

    #[gpui::test]
    fn shift_wheel_scrolls_a_wide_file_editor(cx: &mut TestAppContext) {
        let window =
            cx.add_window(|_, cx| Editor::file("wide ".repeat(850), true, cx).with_line_numbers());
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let position = window
            .update(cx, |editor, _, _| {
                assert!(editor.scroll.max_offset().width > px(0.));
                editor.scroll.bounds().center()
            })
            .unwrap();
        visual.simulate_event(ScrollWheelEvent {
            position,
            delta: ScrollDelta::Lines(point(0., -3.)),
            modifiers: Modifiers {
                shift: true,
                ..Default::default()
            },
            ..Default::default()
        });
        window
            .update(cx, |editor, _, _| {
                assert!(editor.scroll.offset().x < px(0.));
            })
            .unwrap();
    }

    #[gpui::test]
    fn navigation_matches_native_plain_and_rust_editor_states(cx: &mut TestAppContext) {
        #[derive(serde::Deserialize)]
        struct State {
            text: String,
            caret: usize,
            start: usize,
            end: usize,
        }
        #[derive(serde::Deserialize)]
        struct Case {
            initial: String,
            commands: Vec<String>,
            rust: bool,
            states: std::collections::BTreeMap<String, State>,
        }
        let cases: std::collections::BTreeMap<String, Case> =
            serde_json::from_str(include_str!("../tests/data/navigation-oracle.json")).unwrap();
        assert_eq!(cases.len(), 60);
        for (name, case) in cases {
            let editor = cx.new(|cx| {
                Editor::file(case.initial, false, cx)
                    .with_language(case.rust.then_some(Language::Rust))
            });
            editor.update(cx, |editor, cx| editor.caret_to_end(cx));
            for (index, command) in case.commands.iter().enumerate() {
                editor.update(cx, |editor, cx| {
                    if let Some(offsets) = command.strip_prefix("S:") {
                        let (a, b) = offsets.split_once(',').unwrap();
                        let offset = |value: &str| {
                            if value == "all" {
                                editor.text().len()
                            } else {
                                editor.offset_from_utf16(value.parse().unwrap())
                            }
                        };
                        let a = offset(a);
                        let b = offset(b);
                        editor.anchor = a;
                        editor.selection = a.min(b)..a.max(b);
                        editor.caret = b;
                        editor.break_undo_group();
                        editor.selection_changed(cx);
                    } else if command == "U" || command == "R" {
                        editor.restore_history(command == "R", cx);
                    } else {
                        match command.strip_prefix("K:").unwrap() {
                            "EditorNextWord" => editor.word_move(nav::Word::Next, false, cx),
                            "EditorPreviousWord" => {
                                editor.word_move(nav::Word::Previous, false, cx)
                            }
                            "EditorNextWordWithSelection" => {
                                editor.word_move(nav::Word::Next, true, cx)
                            }
                            "EditorPreviousWordWithSelection" => {
                                editor.word_move(nav::Word::Previous, true, cx)
                            }
                            "EditorDeleteToWordEnd" => {
                                editor.word_delete(nav::Word::DeleteNext, cx)
                            }
                            "EditorDeleteToWordStart" => {
                                editor.word_delete(nav::Word::DeletePrevious, cx)
                            }
                            "EditorLineStart" => editor.line_home(false, cx),
                            "EditorLineStartWithSelection" => editor.line_home(true, cx),
                            "EditorLineEnd" => editor.line_end(false, cx),
                            "EditorLineEndWithSelection" => editor.line_end(true, cx),
                            "EditorUp" => editor.vertical_select(-1, false, cx),
                            "EditorDown" => editor.vertical_select(1, false, cx),
                            "EditorUpWithSelection" => editor.vertical_select(-1, true, cx),
                            "EditorDownWithSelection" => editor.vertical_select(1, true, cx),
                            "EditorTextStartWithSelection" => editor.move_to(0, true, cx),
                            "EditorTextEndWithSelection" => {
                                let end = editor.text().len();
                                editor.move_to(end, true, cx)
                            }
                            "EditorTextEnd" => {
                                let end = editor.text().len();
                                editor.move_to(end, false, cx)
                            }
                            "EditorLeft" => editor.move_to(editor.previous(), false, cx),
                            action => panic!("Unsupported navigation action {action}"),
                        }
                    }
                    let expected = &case.states[&format!("step{}", index + 1)];
                    assert_eq!(&*editor.text(), &expected.text, "{name} {command}");
                    assert_eq!(
                        (editor.caret, editor.selection.clone()),
                        (expected.caret, expected.start..expected.end),
                        "{name} {command}"
                    );
                });
            }
        }
    }

    fn text(editor: &Entity<Editor>, cx: &TestAppContext) -> String {
        cx.read(|cx| editor.read(cx).text_owned())
    }

    #[gpui::test]
    fn fragment_indentation_keeps_source_text_and_independent_caret_with_shared_history(
        cx: &mut TestAppContext,
    ) {
        let original = "prefix|one\ntwo|suffix";
        let source = cx.new(|cx| Editor::file(original.into(), false, cx));
        let document = cx.read(|cx| source.read(cx).document());
        let fragment = cx.new(|cx| Editor::from_document(document.fragment(7..14).unwrap(), cx));
        fragment.update(cx, |editor, cx| {
            editor.move_to(7, false, cx);
            editor.move_to(0, true, cx);
            assert!(editor.indent_lines(false, cx));
            assert_eq!(
                editor.selection_state(),
                Selection::new(0..15, 15).with_caret(4)
            );
            assert!(editor.indent_lines(false, cx));
            assert_eq!(
                editor.selection_state(),
                Selection::new(0..23, 23).with_caret(8)
            );
        });
        assert_eq!(text(&source, cx), "prefix|        one\n        two|suffix");
        source.update(cx, |editor, cx| editor.restore_history(false, cx));
        assert_eq!(text(&fragment, cx), "        one\n        two");
        source.update(cx, |editor, cx| editor.restore_history(false, cx));
        assert_eq!(text(&fragment, cx), "    one\n    two");
        fragment.update(cx, |editor, cx| {
            assert_eq!(editor.caret(), 4);
            editor.restore_history(false, cx);
            assert_eq!(editor.selection_state(), Selection::new(0..7, 7));
            editor.restore_history(true, cx);
            assert_eq!(
                editor.selection_state(),
                Selection::new(0..15, 15).with_caret(4)
            );
            editor.restore_history(true, cx);
            assert_eq!(
                editor.selection_state(),
                Selection::new(0..23, 23).with_caret(8)
            );
        });
        assert_eq!(text(&source, cx), "prefix|        one\n        two|suffix");
    }

    #[gpui::test]
    fn indentation_events_preserve_unchanged_prefix_fragments_and_readonly_views(
        cx: &mut TestAppContext,
    ) {
        let source = cx.new(|cx| Editor::file("    one\n    two".into(), false, cx));
        let document = cx.read(|cx| source.read(cx).document());
        let prefix = cx.new(|cx| Editor::from_document(document.fragment(0..2).unwrap(), cx));
        source.update(cx, |editor, cx| {
            editor.move_to(0, false, cx);
            let end = editor.text().len();
            editor.move_to(end, true, cx);
            assert!(editor.indent_lines(false, cx));
        });
        assert_eq!(text(&prefix, cx), "  ");
        source.update(cx, |editor, cx| editor.restore_history(false, cx));
        assert_eq!(text(&prefix, cx), "  ");
        prefix.update(cx, |editor, cx| {
            editor.set_read_only(true);
            assert!(!editor.indent_lines(false, cx));
            assert!(!editor.indent_lines(true, cx));
        });
        assert_eq!(text(&source, cx), "    one\n    two");
    }

    #[gpui::test]
    fn grouped_typing_undo_preserves_greedy_fragment_markers(cx: &mut TestAppContext) {
        let source = cx.new(|cx| Editor::file(String::new(), false, cx));
        source.update(cx, |editor, cx| {
            for character in "abc".chars() {
                let caret = editor.caret();
                assert!(editor.replace_command(
                    caret..caret,
                    &character.to_string(),
                    Some(Command::Typing),
                    cx
                ));
            }
        });
        let document = cx.read(|cx| source.read(cx).document());
        let fragment = cx.new(|cx| Editor::from_document(document.fragment(0..1).unwrap(), cx));
        assert_eq!(text(&fragment, cx), "a");
        source.update(cx, |editor, cx| editor.restore_history(false, cx));
        assert_eq!(text(&source, cx), "");
        assert_eq!(text(&fragment, cx), "");
        cx.read(|cx| assert!(!fragment.read(cx).read_only));
        fragment.update(cx, |editor, cx| editor.restore_history(true, cx));
        assert_eq!(text(&source, cx), "abc");
        assert_eq!(text(&fragment, cx), "abc");
    }

    #[gpui::test]
    fn long_history_stream_preserves_greedy_markers_without_step_objects(cx: &mut TestAppContext) {
        let source = cx.new(|cx| Editor::file(String::new(), false, cx));
        source.update(cx, |editor, cx| {
            for _ in 0..30000 {
                let caret = editor.caret();
                assert!(editor.replace_command(caret..caret, "x", Some(Command::Typing), cx));
            }
        });
        let document = cx.read(|cx| source.read(cx).document());
        let fragment = cx.new(|cx| Editor::from_document(document.fragment(0..1).unwrap(), cx));
        let retained = document.0.state.borrow().history_memory_bytes();
        assert!(retained < 40_000);
        source.update(cx, |editor, cx| editor.restore_history(false, cx));
        assert_eq!(text(&source, cx), "");
        assert_eq!(text(&fragment, cx), "");
        fragment.update(cx, |editor, cx| editor.restore_history(true, cx));
        assert_eq!(text(&source, cx), "x".repeat(30000));
        assert_eq!(text(&fragment, cx), text(&source, cx));
        assert!(document.0.state.borrow().history_memory_bytes() < 40_000);
    }

    #[gpui::test]
    fn navigation_splits_typing_and_grouped_undo_restores_unicode_selection(
        cx: &mut TestAppContext,
    ) {
        let editor = cx.new(|cx| Editor::file("old".into(), false, cx));
        editor.update(cx, |editor, cx| {
            editor.selection = 0..3;
            editor.anchor = 3;
            assert!(editor.replace_command(0..3, "α", Some(Command::Typing), cx));
            assert!(editor.replace_command(2..2, "😀", Some(Command::Typing), cx));
            editor.restore_history(false, cx);
            assert_eq!(&*editor.text(), "old");
            assert_eq!(editor.selection, 0..3);
            assert_eq!(editor.anchor, 3);
            editor.restore_history(true, cx);
            assert_eq!(&*editor.text(), "α😀");
            assert_eq!(editor.caret(), 6);
            editor.move_to(6, false, cx);
            assert!(editor.replace_command(6..6, "tail", Some(Command::Typing), cx));
            editor.restore_history(false, cx);
            assert_eq!(&*editor.text(), "α😀");
            editor.restore_history(false, cx);
            assert_eq!(&*editor.text(), "old");
        });
    }

    #[gpui::test]
    fn keyword_runs_in_fragments_use_the_full_line(cx: &mut TestAppContext) {
        let source = "let value = \"return\";";
        let editor = cx
            .new(|cx| Editor::file(source.into(), false, cx).with_file_syntax("file.rs".as_ref()));
        let document = cx.read(|cx| editor.read(cx).document());
        let quoted = source.find("return").unwrap();
        let fragment = |range, cx: &mut TestAppContext| {
            cx.new(|cx| Editor::from_document(document.fragment(range).unwrap(), cx))
        };
        let plain = fragment(quoted..quoted + 6, cx);
        let keyword = fragment(1..3, cx);
        let base = TextRun {
            len: 6,
            font: font(FILE_FONT),
            color: rgb(0xbcbec4).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        cx.read(|cx| {
            let runs = plain.read(cx).syntax_runs(0..6, base.clone());
            assert_eq!(runs.len(), 1);
            assert_eq!(runs[0].len, 6);
            assert_eq!(runs[0].color, base.color);
            let runs = keyword.read(cx).syntax_runs(0..2, base);
            assert_eq!(runs.len(), 1);
            assert_eq!(runs[0].len, 2);
            assert_eq!(runs[0].color, rgb(rustgit_client::keywords::COLOR).into());
        });
    }

    #[gpui::test]
    fn fragment_views_publish_edits_and_share_source_undo(cx: &mut TestAppContext) {
        let original = "head α\nβeta\ngamma\ntail\n";
        let source = cx.new(|cx| Editor::file(original.into(), false, cx));
        let document = cx.read(|cx| source.read(cx).document());
        let start = original.find("eta").unwrap();
        let end = original.find("gamma").unwrap() + 3;
        let selected = document.fragment(start..end).unwrap();
        let fragment = cx.new(|cx| Editor::from_document(selected.clone(), cx).with_line_numbers());
        let duplicate = cx.new(|cx| Editor::from_document(selected, cx));
        let memory = cx.new(|cx| Editor::from_document(document, cx));
        memory.update(cx, |editor, cx| editor.caret_to_end(cx));
        let snapshot = cx.read(|cx| fragment.read(cx).view_snapshot().unwrap());
        assert_eq!(snapshot.as_str(), "eta\ngam");
        fragment.update(cx, |editor, cx| assert!(editor.replace(0..3, "NEW😀", cx)));
        assert_eq!(text(&source, cx), "head α\nβNEW😀\ngamma\ntail\n");
        assert_eq!(text(&fragment, cx), "NEW😀\ngam");
        assert_eq!(text(&duplicate, cx), text(&fragment, cx));
        assert_eq!(text(&memory, cx), text(&source, cx));
        assert_eq!(snapshot.as_str(), "eta\ngam");
        cx.read(|cx| {
            let fragment = fragment.read(cx);
            assert_eq!(fragment.caret(), "NEW😀".len());
            assert_eq!(fragment.displayed_line(0), Some(2));
            assert_eq!(fragment.displayed_line(1), Some(3));
            assert_eq!(fragment.line_start(1), Some("NEW😀\n".len()));
            assert_eq!(memory.read(cx).caret(), memory.read(cx).text().len());
            assert_eq!(source.read(cx).caret(), 0);
        });
        fragment.update(cx, |editor, cx| editor.restore_history(false, cx));
        assert_eq!(text(&source, cx), original);
        assert_eq!(text(&fragment, cx), "eta\ngam");
        source.update(cx, |editor, cx| editor.restore_history(true, cx));
        assert_eq!(text(&fragment, cx), "eta\ngam");
        source.update(cx, |editor, cx| editor.restore_history(true, cx));
        assert_eq!(text(&fragment, cx), "NEW😀\ngam");
    }

    #[gpui::test]
    fn focused_history_matches_every_native_caret_state(cx: &mut TestAppContext) {
        #[derive(serde::Deserialize)]
        struct State {
            text: String,
            caret: usize,
            start: usize,
            end: usize,
        }
        #[derive(serde::Deserialize)]
        struct Case {
            initial: String,
            commands: Vec<String>,
            transparent: bool,
            states: std::collections::BTreeMap<String, State>,
        }
        let cases: std::collections::BTreeMap<String, Case> =
            serde_json::from_str(include_str!("../tests/data/caret-oracle.json")).unwrap();
        assert_eq!(cases.len(), 18);
        let mut states = 0;
        for (name, case) in cases {
            let editor = cx.new(|cx| Editor::file(case.initial, false, cx));
            editor.update(cx, |editor, cx| {
                editor.caret_to_end(cx);
                editor.history_transparent = case.transparent;
                for (index, command) in case.commands.iter().enumerate() {
                    let before = editor.snapshot();
                    let revision = editor.revision();
                    if let Some(offsets) = command.strip_prefix("S:") {
                        let offsets: Vec<_> = offsets
                            .split(',')
                            .map(|s| {
                                if s == "all" {
                                    editor.text().encode_utf16().count()
                                } else {
                                    s.parse().unwrap()
                                }
                            })
                            .collect();
                        let start = editor.utf8_range(offsets[0]..offsets[0]).start;
                        let end = editor.utf8_range(offsets[1]..offsets[1]).start;
                        editor.move_to(start, false, cx);
                        editor.move_to(end, true, cx);
                    } else if let Some(text) = command.strip_prefix("T:") {
                        for character in text.chars() {
                            assert!(editor.replace_command(
                                editor.selection.clone(),
                                &character.to_string(),
                                Some(Command::Typing),
                                cx
                            ));
                        }
                    } else {
                        match command.as_str() {
                            "U" => editor.restore_history(false, cx),
                            "R" => editor.restore_history(true, cx),
                            "K:Tab" => {
                                assert!(editor.indent_lines(false, cx));
                            }
                            "K:EditorLeft" => {
                                let offset = if editor.selection.is_empty() {
                                    editor.previous()
                                } else {
                                    editor.selection.start
                                };
                                editor.move_to(offset, false, cx);
                            }
                            "K:EditorLineStart" => {
                                let start = editor
                                    .line_range(editor.row_for_offset(editor.caret()))
                                    .start;
                                editor.move_to(start, false, cx);
                            }
                            "K:EditorLineEnd" => {
                                let end =
                                    editor.line_range(editor.row_for_offset(editor.caret())).end;
                                editor.move_to(end, false, cx);
                            }
                            "K:EditorDown" => editor.vertical(1, cx),
                            "K:EditorBackSpace" => {
                                let range = editor.previous()..editor.caret();
                                assert!(editor.replace_command(
                                    range,
                                    "",
                                    Some(Command::Delete),
                                    cx
                                ));
                            }
                            _ => panic!("Unsupported native command: {command}"),
                        }
                    }
                    let phase = format!("step{}", index + 1);
                    let expected = &case.states[&phase];
                    assert_eq!(&*editor.text(), expected.text, "{name} {phase}");
                    assert_eq!(
                        (editor.caret(), editor.selection.start, editor.selection.end),
                        (expected.caret, expected.start, expected.end),
                        "{name} {phase}"
                    );
                    if before.as_str() == expected.text && matches!(command.as_str(), "U" | "R") {
                        assert_eq!(
                            editor.revision(),
                            revision,
                            "{name} {phase}: selection-only history changed revision"
                        );
                        assert!(Arc::ptr_eq(&before, &editor.snapshot()));
                    }
                    states += 1;
                }
            });
        }
        assert_eq!(states, 108);
    }

    #[gpui::test]
    fn nested_views_follow_external_changes_and_invalid_ranges_stop_editing(
        cx: &mut TestAppContext,
    ) {
        let source = cx.new(|cx| Editor::file("prefix|selected|suffix".into(), false, cx));
        let document = cx.read(|cx| source.read(cx).document());
        let selected = document.fragment(7..15).unwrap();
        let inner = selected.fragment(2..6).unwrap();
        let fragment = cx.new(|cx| Editor::from_document(selected, cx));
        let nested = cx.new(|cx| Editor::from_document(inner, cx));
        source.update(cx, |editor, cx| assert!(editor.replace(0..0, "α\n", cx)));
        assert_eq!(text(&fragment, cx), "selected");
        assert_eq!(text(&nested, cx), "lect");
        cx.read(|cx| assert_eq!(fragment.read(cx).displayed_line(0), Some(2)));
        nested.update(cx, |editor, cx| assert!(editor.replace(0..4, "Щ", cx)));
        assert_eq!(text(&fragment, cx), "seЩed");
        assert_eq!(text(&source, cx), "α\nprefix|seЩed|suffix");
        source.update(cx, |editor, cx| editor.replace_document("gone", cx));
        assert_eq!(text(&fragment, cx), "Invalid selection range");
        assert_eq!(text(&nested, cx), "Invalid selection range");
        fragment.update(cx, |editor, cx| {
            assert!(editor.read_only);
            assert!(!editor.replace(0..0, "bad", cx));
            assert_eq!(editor.displayed_line(0), None);
        });
        assert_eq!(text(&source, cx), "gone");
        source.update(cx, |editor, cx| editor.restore_history(false, cx));
        assert_eq!(text(&source, cx), "α\nprefix|seЩed|suffix");
        assert_eq!(text(&fragment, cx), "Invalid selection range");
    }

    #[gpui::test]
    fn fragment_batches_and_budget_failures_are_atomic(cx: &mut TestAppContext) {
        let budget = rustgit_client::editor_file::Budget::new(10);
        let source = cx.new(|cx| {
            Editor::file("0|αβ|9".into(), false, cx).with_budget(budget.reserve(8).unwrap())
        });
        let document = cx.read(|cx| source.read(cx).document());
        let fragment = cx.new(|cx| Editor::from_document(document.fragment(2..6).unwrap(), cx));
        fragment.update(cx, |editor, cx| {
            assert!(editor.apply_diff_edits(
                vec![
                    rustgit_client::diff_edit::Modification {
                        range: 0..2,
                        text: "γγ".into()
                    },
                    rustgit_client::diff_edit::Modification {
                        range: 2..4,
                        text: "δ".into()
                    },
                ],
                true,
                cx
            ))
        });
        assert_eq!(text(&source, cx), "0|γγδ|9");
        fragment.update(cx, |editor, cx| editor.restore_history(false, cx));
        assert_eq!(text(&source, cx), "0|αβ|9");
        let revision = cx.read(|cx| source.read(cx).revision());
        fragment.update(cx, |editor, cx| {
            assert!(!editor.replace(0..0, "123", cx));
            assert!(!editor.replace(1..1, "x", cx));
            assert!(!editor.apply_diff_edits(
                vec![rustgit_client::diff_edit::Modification {
                    range: 0..20,
                    text: "bad".into()
                }],
                true,
                cx
            ));
        });
        assert_eq!(text(&source, cx), "0|αβ|9");
        assert_eq!(cx.read(|cx| source.read(cx).revision()), revision);
        fragment.update(cx, |editor, cx| editor.restore_history(true, cx));
        assert_eq!(text(&fragment, cx), "γγδ");
    }

    #[gpui::test]
    fn fragment_line_numbers_and_utf16_use_local_text(cx: &mut TestAppContext) {
        let original = format!("{}α😀\n", "x\n".repeat(999));
        let source = cx.new(|cx| Editor::file(original.clone(), false, cx));
        let document = cx.read(|cx| source.read(cx).document());
        let start = original.find('α').unwrap();
        let fragment = cx.new(|cx| {
            Editor::from_document(document.fragment(start..original.len()).unwrap(), cx)
                .with_line_numbers()
        });
        cx.read(|cx| {
            let editor = fragment.read(cx);
            assert_eq!(editor.line_count(), 2);
            assert_eq!(editor.displayed_line(0), Some(1000));
            assert_eq!(editor.displayed_line(1), Some(1001));
            assert_eq!(editor.line_range(1), "α😀\n".len().."α😀\n".len());
            assert_eq!(editor.offset_from_utf16(3), "α😀".len());
            assert_eq!(editor.to_utf16("α😀".len()), 3);
        });
        fragment.update(cx, |editor, cx| {
            editor.set_read_only(true);
            assert!(!editor.replace(0..0, "bad", cx));
            editor.restore_history(false, cx);
        });
        assert_eq!(text(&source, cx), original);
    }

    #[gpui::test]
    fn readonly_source_permissions_follow_full_and_fragment_handles(cx: &mut TestAppContext) {
        let source = cx.new(|cx| Editor::file("prefix|readonly|suffix".into(), true, cx));
        let document = cx.read(|cx| source.read(cx).document());
        let duplicate = cx.new(|cx| Editor::from_document(document.clone(), cx));
        let fragment = cx.new(|cx| Editor::from_document(document.fragment(7..15).unwrap(), cx));
        for editor in [duplicate, fragment] {
            editor.update(cx, |editor, cx| {
                assert!(editor.read_only);
                assert!(!editor.replace(0..0, "bad", cx));
                editor.restore_history(false, cx);
            });
        }
        assert_eq!(text(&source, cx), "prefix|readonly|suffix");
    }

    #[gpui::test]
    fn diff_transfers_use_fragment_lines_and_preserve_source_prefix_and_suffix(
        cx: &mut TestAppContext,
    ) {
        let original = "prefix|α old\nβ keep|suffix";
        let source = cx.new(|cx| Editor::file(original.into(), false, cx));
        let document = cx.read(|cx| source.read(cx).document());
        let start = original.find('α').unwrap();
        let end = original.find("|suffix").unwrap();
        let fragment =
            cx.new(|cx| Editor::from_document(document.fragment(start..end).unwrap(), cx));
        let disk = cx.new(|cx| Editor::file("γ new\nβ keep".into(), true, cx));
        let block = Block {
            start: [0, 0],
            end: [1, 1],
        };
        let edit = cx.read(|cx| {
            fragment
                .read(cx)
                .diff_edit(disk.read(cx), &block, false)
                .unwrap()
        });
        fragment.update(cx, |editor, cx| {
            assert!(editor.apply_diff_edit(edit, true, cx))
        });
        assert_eq!(text(&source, cx), "prefix|γ new\nβ keep|suffix");
        fragment.update(cx, |editor, cx| editor.restore_history(false, cx));
        assert_eq!(text(&source, cx), original);
        let edit = cx.read(|cx| {
            fragment
                .read(cx)
                .diff_edit(disk.read(cx), &block, true)
                .unwrap()
        });
        fragment.update(cx, |editor, cx| {
            assert!(editor.apply_diff_edit(edit, true, cx))
        });
        assert_eq!(text(&source, cx), "prefix|α old\nγ new\nβ keep|suffix");
        assert_eq!(text(&disk, cx), "γ new\nβ keep");
    }
}

pub struct Editor {
    document: DocumentHandle,
    pub focus: FocusHandle,
    pub show_caret: bool,
    placeholder: SharedString,
    multiline: bool,
    selection: Range<usize>,
    anchor: usize,
    caret: usize,
    preferred_column: Option<usize>,
    preferred_x: Option<Pixels>,
    is_file: bool,
    search_preview: Option<Range<usize>>,
    find: Option<find_ui::State>,
    history_transparent: bool,
    marked: Option<Range<usize>>,
    lines: Vec<(usize, usize, ShapedLine)>,
    projection: Option<Arc<Projection>>,
    scroll: ScrollHandle,
    scrollbars: Option<Scrollbars>,
    diff_stripes: ChangeStripes,
    read_only: bool,
    diagnostics: bool,
    reported_row: Option<usize>,
    bounds: Option<Bounds<Pixels>>,
    selecting: bool,
    line_numbers: bool,
    custom_line_height: Option<Pixels>,
    viewport: Option<Bounds<Pixels>>,
    line_anchor: Option<usize>,
    word_anchor: Option<Range<usize>>,
    reported_gutter: Option<(Bounds<Pixels>, usize, usize, Pixels)>,
    diff_blocks: Arc<[Block]>,
    diff_peer: Option<(WeakEntity<Editor>, [u64; 2])>,
    diff_side: Option<usize>,
    diff_actions: bool,
    diff_can_transfer: bool,
    word_diff: bool,
    diff_hover: Option<usize>,
    fold_hover: Option<usize>,
    reported_input_focus: Option<bool>,
    scroll_events: bool,
    observed_scroll: Option<Point<Pixels>>,
    suppressed_scroll: Option<Point<Pixels>>,
}

pub struct Submitted;
impl EventEmitter<Submitted> for Editor {}
pub struct LimitReached;
impl EventEmitter<LimitReached> for Editor {}
pub struct Scrolled {
    pub previous: Point<Pixels>,
    pub offset: Point<Pixels>,
    pub height: Pixels,
    pub line_height: Pixels,
    pub empty: bool,
}
impl EventEmitter<Scrolled> for Editor {}
pub struct DiffAction {
    pub index: usize,
    pub append: bool,
    pub window: AnyWindowHandle,
}
impl EventEmitter<DiffAction> for Editor {}
pub struct DiffContextRequested {
    pub position: Point<Pixels>,
    pub window: AnyWindowHandle,
}
impl EventEmitter<DiffContextRequested> for Editor {}
pub struct FoldRequested {
    pub group: usize,
    pub row: Option<usize>,
}
impl EventEmitter<FoldRequested> for Editor {}

impl Editor {
    pub fn new(placeholder: &str, multiline: bool, cx: &mut Context<Self>) -> Self {
        Self::with_document(
            DocumentHandle::new(String::new(), 256 * 1024),
            placeholder,
            multiline,
            false,
            cx,
        )
    }

    fn with_document(
        mut document: DocumentHandle,
        placeholder: &str,
        multiline: bool,
        read_only: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let read_only = read_only || document.range_in(&document.0.state.borrow()).is_err();
        document.2 = read_only;
        document
            .0
            .views
            .borrow_mut()
            .retain(|view| view.upgrade().is_some());
        document.0.views.borrow_mut().push(cx.entity().downgrade());
        Self {
            document,
            focus: cx.focus_handle(),
            show_caret: true,
            placeholder: placeholder.to_owned().into(),
            multiline,
            selection: 0..0,
            anchor: 0,
            caret: 0,
            is_file: false,
            search_preview: None,
            find: None,
            history_transparent: false,
            preferred_column: None,
            preferred_x: None,
            marked: None,
            lines: Vec::new(),
            projection: None,
            scroll: ScrollHandle::new(),
            scrollbars: multiline.then(Scrollbars::default),
            diff_stripes: ChangeStripes::default(),
            read_only,
            diagnostics: std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some(),
            reported_row: None,
            bounds: None,
            selecting: false,
            line_numbers: false,
            custom_line_height: None,
            viewport: None,
            line_anchor: None,
            word_anchor: None,
            reported_gutter: None,
            diff_blocks: Arc::from([]),
            diff_peer: None,
            diff_side: None,
            diff_actions: false,
            diff_can_transfer: false,
            word_diff: false,
            diff_hover: None,
            fold_hover: None,
            reported_input_focus: None,
            scroll_events: false,
            observed_scroll: None,
            suppressed_scroll: None,
        }
    }

    pub fn file(text: String, read_only: bool, cx: &mut Context<Self>) -> Self {
        Self::shared_file(Arc::new(text), read_only, cx)
    }

    pub fn shared_file(text: Arc<String>, read_only: bool, cx: &mut Context<Self>) -> Self {
        let mut editor = Self::with_document(
            DocumentHandle::from_shared(text, rustgit_client::git::DIFF_LIMIT),
            "",
            true,
            read_only,
            cx,
        );
        editor.is_file = true;
        editor
    }

    pub fn with_budget(self, lease: rustgit_client::editor_file::Lease) -> Self {
        self.document
            .0
            .state
            .borrow_mut()
            .attach_budget(lease)
            .expect("reserved editor text");
        self
    }

    pub fn with_history_budget(self, budget: &rustgit_client::editor_file::Budget) -> Self {
        self.document
            .0
            .state
            .borrow_mut()
            .attach_history_budget(budget.reserve(0).expect("empty history"));
        self
    }

    pub fn retained_document_bytes(&self) -> usize {
        self.document.0.state.borrow().retained_bytes()
    }

    pub fn with_file_syntax(self, path: &std::path::Path) -> Self {
        self.with_language(Language::for_path(path))
    }

    pub fn with_language(self, language: Option<Language>) -> Self {
        self.document.0.language.set(language);
        self
    }

    pub fn suspend_rendering(&mut self) {
        if self.bounds.is_none() && self.lines.is_empty() {
            return;
        }
        if let Some(scrollbars) = &self.scrollbars {
            scrollbars.clear_drag();
        }
        self.lines = Vec::new();
        self.bounds = None;
        self.viewport = None;
        self.selecting = false;
        self.line_anchor = None;
        self.word_anchor = None;
        self.reported_row = None;
        self.reported_gutter = None;
        self.reported_input_focus = None;
        self.compact_cached_text();
    }

    pub fn compact_cached_text(&mut self) {
        self.document.0.state.borrow_mut().compact_text();
    }

    pub fn resume_file_view(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        self.document.0.language.set(Language::for_path(path));
        cx.notify();
    }

    pub fn document(&self) -> DocumentHandle {
        let mut document = self.document.clone();
        document.2 = self.read_only;
        document
    }

    fn syntax_runs(&self, local: Range<usize>, base: TextRun) -> Vec<TextRun> {
        let Some(language) = self.document.language() else {
            return vec![base];
        };
        let Ok(source) = self.document.source_range(local) else {
            return vec![base];
        };
        let document = self.document.0.state.borrow();
        let text = document.text();
        let scan = if self.document.1.is_some() {
            nav::line(text, source.start)
        } else {
            source.clone()
        };
        let mut runs = Vec::new();
        let mut offset = source.start;
        for span in language.ranges(&text[scan.clone()]) {
            let start = (scan.start + span.start).max(source.start);
            let end = (scan.start + span.end).min(source.end);
            if start >= source.end {
                break;
            }
            if end <= offset {
                continue;
            }
            if start > offset {
                let mut plain = base.clone();
                plain.len = start - offset;
                runs.push(plain);
            }
            let mut run = base.clone();
            run.len = end - start;
            run.color = rgb(rustgit_client::keywords::COLOR).into();
            runs.push(run);
            offset = end;
        }
        if offset < source.end || runs.is_empty() {
            let mut plain = base;
            plain.len = source.end - offset;
            runs.push(plain);
        }
        runs
    }
    pub fn from_document(document: DocumentHandle, cx: &mut Context<Self>) -> Self {
        let read_only = document.2;
        let mut editor = Self::with_document(document, "", true, read_only, cx);
        editor.is_file = true;
        editor
    }

    pub(crate) fn restore_view_state(&mut self, selection: Selection, scroll: Point<Pixels>) {
        self.selection = selection.range;
        self.anchor = selection.anchor;
        self.caret = selection.caret;
        self.scroll.set_offset(scroll);
    }

    pub(crate) fn session_view(&self) -> rustgit_client::editor_session::View {
        let offset = self.scroll.offset();
        rustgit_client::editor_session::View {
            start: self.selection.start,
            end: self.selection.end,
            caret: self.caret,
            anchor: self.anchor,
            scroll: [f32::from(offset.x), f32::from(offset.y)],
        }
    }

    pub(crate) fn restore_session_view(&mut self, view: rustgit_client::editor_session::View) {
        let clamp = |offset: usize| {
            let text = self.text();
            let mut offset = offset.min(text.len());
            while !text.is_char_boundary(offset) {
                offset -= 1;
            }
            offset
        };
        let start = clamp(view.start);
        let end = clamp(view.end).max(start);
        let selection =
            Selection::new(start..end, clamp(view.anchor)).with_caret(clamp(view.caret));
        self.restore_view_state(
            selection,
            point(px(view.scroll[0].min(0.)), px(view.scroll[1].min(0.))),
        );
    }
    pub fn text(&self) -> Ref<'_, str> {
        Ref::map(self.document.0.state.borrow(), |document| {
            self.document
                .range_in(document)
                .map_or("Invalid selection range", |range| &document.text()[range])
        })
    }
    pub fn text_owned(&self) -> String {
        self.text().to_string()
    }
    pub fn snapshot(&self) -> Arc<String> {
        if self.document.1.is_some() {
            Arc::new(self.text_owned())
        } else {
            self.document.0.state.borrow().snapshot()
        }
    }
    pub fn view_snapshot(&self) -> Result<ViewSnapshot, DocumentError> {
        let document = self.document.0.state.borrow();
        self.document.1.as_ref().map_or_else(
            || Ok(ViewSnapshot::whole(document.snapshot())),
            |fragment| fragment.borrow().snapshot(&document),
        )
    }
    pub fn revision(&self) -> u64 {
        self.document.0.state.borrow().revision()
    }
    pub fn with_diff_side(mut self, side: usize) -> Self {
        self.diff_side = Some(side);
        self
    }
    pub fn with_word_diff(mut self) -> Self {
        self.word_diff = true;
        self
    }
    pub fn set_diff_blocks(
        &mut self,
        blocks: Arc<[Block]>,
        peer: WeakEntity<Editor>,
        revisions: [u64; 2],
        actions: bool,
        cx: &mut Context<Self>,
    ) {
        self.diff_blocks = blocks;
        self.diff_peer = Some((peer, revisions));
        self.diff_actions = actions;
        self.diff_can_transfer = actions;
        self.diff_hover = None;
        self.reported_gutter = None;
        self.update_diff_stripes();
        cx.notify();
    }
    fn update_diff_stripes(&mut self) {
        let Some(side) = self.diff_side else {
            return;
        };
        let rows = self
            .projection
            .as_ref()
            .map_or_else(|| self.line_count(), |projection| projection.visual_rows());
        self.diff_stripes = ChangeStripes::new(
            rows,
            self.diff_blocks.iter().enumerate().map(|(index, block)| {
                let span = self.projection.as_ref().map_or_else(
                    || block.lines(side),
                    |projection| projection.block_bounds(block, index, side),
                );
                (block.kind(), span)
            }),
        );
    }
    pub fn set_diff_actions(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.diff_actions != enabled {
            self.diff_actions = enabled;
            if !enabled {
                self.diff_hover = None;
            }
            cx.notify();
        }
    }
    pub fn diff_geometry(&self) -> Option<(Bounds<Pixels>, Pixels, Pixels)> {
        self.viewport
            .map(|viewport| (viewport, self.scroll.offset().y, self.line_height()))
    }
    pub fn has_projection(&self) -> bool {
        self.projection.is_some()
    }
    pub fn set_projection(&mut self, projection: Option<Arc<Projection>>, cx: &mut Context<Self>) {
        let y = f32::from(-self.scroll.offset().y).max(0.);
        let height = f32::from(self.line_height());
        let logical = self.logical_row_at_visual((y / height).floor() as usize);
        self.projection =
            projection.filter(|projection| projection.logical_rows() == self.line_count());
        self.update_diff_stripes();
        rustgit_client::diagnostic!(
            "EDITOR_FOLD_STATE read_only={} regions={}",
            self.read_only,
            self.projection
                .as_ref()
                .map_or(0, |projection| projection.fold_count())
        );
        rustgit_client::diagnostic!(
            "EDITOR_PROJECTION read_only={} logical_rows={} visual_rows={} padding={}",
            self.read_only,
            self.line_count(),
            self.projection
                .as_ref()
                .map_or(self.line_count(), |projection| projection.visual_rows()),
            self.projection
                .as_ref()
                .map_or(0, |projection| projection.padding_count())
        );
        let offset = point(
            self.scroll.offset().x,
            -px(self.visual_row(logical) as f32 * height + y % height),
        );
        self.suppressed_scroll = Some(offset);
        self.scroll.set_offset(offset);
        self.lines.clear();
        self.reported_gutter = None;
        cx.notify();
    }
    fn visual_row(&self, logical: usize) -> usize {
        self.projection
            .as_ref()
            .map_or(logical, |projection| projection.logical_to_visual(logical))
    }
    pub fn logical_row_at_visual(&self, visual: usize) -> usize {
        match self
            .projection
            .as_ref()
            .map_or(ProjectedRow::Text(visual), |projection| {
                projection.row(visual)
            }) {
            ProjectedRow::Text(line)
            | ProjectedRow::Padding { line, .. }
            | ProjectedRow::Fold { line, .. } => line.min(self.line_count().saturating_sub(1)),
        }
    }
    pub fn caret_row(&self) -> usize {
        self.row_for_offset(self.caret())
    }
    pub fn projected_row(&self, logical: usize) -> usize {
        self.visual_row(logical)
    }
    pub fn has_folding(&self) -> bool {
        self.projection
            .as_ref()
            .is_some_and(|projection| projection.fold_count() > 0)
    }
    pub fn block_visual_bounds(&self, block: &Block, index: usize, side: usize) -> Range<usize> {
        self.projection.as_ref().map_or_else(
            || block.lines(side),
            |projection| projection.block_bounds(block, index, side),
        )
    }
    fn cached_line(&self, row: usize) -> Option<&(usize, usize, ShapedLine)> {
        self.lines
            .binary_search_by_key(&row, |(row, _, _)| *row)
            .ok()
            .map(|index| &self.lines[index])
    }
    pub fn diff_edit(
        &self,
        source: &Editor,
        block: &Block,
        append: bool,
    ) -> Option<rustgit_client::diff_edit::Modification> {
        let lines = if append {
            block.end[1]..block.end[1]
        } else {
            block.lines(1)
        };
        let target = self.document.0.state.borrow();
        let source_text = source.document.0.state.borrow();
        let target_view = DocumentView::new(&target, self.document.range_in(&target).ok()?).ok()?;
        let source_view =
            DocumentView::new(&source_text, source.document.range_in(&source_text).ok()?).ok()?;
        rustgit_client::diff_edit::modification(&target_view, lines, &source_view, block.lines(0))
    }
    pub fn apply_diff_edit(
        &mut self,
        edit: rustgit_client::diff_edit::Modification,
        capture_editor: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read_only {
            return false;
        }
        let result = (|| {
            let range = self.document.source_range(edit.range)?;
            let selection = self.document.source_selection(&self.selection_state())?;
            self.document
                .0
                .state
                .borrow_mut()
                .replace_preserving_selection_in_context(
                    range,
                    edit.text,
                    selection,
                    capture_editor,
                )
        })();
        self.apply_change(result, cx)
    }
    pub fn selected_diff_lines(&self) -> Range<usize> {
        let end = self.selection.end.min(self.text().len());
        let first = self.row_for_offset(self.selection.start.min(end));
        let last = if end == self.text().len() {
            self.line_count()
        } else {
            self.row_for_offset(end)
        };
        first..last + 1
    }
    pub fn has_selection(&self) -> bool {
        !self.selection.is_empty()
    }
    pub fn selection_document(&self) -> Result<DocumentHandle, DocumentError> {
        if self.has_selection() {
            self.document().fragment(self.selection.clone())
        } else {
            Ok(self.document())
        }
    }
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }
    pub fn caret_to_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let row = row.min(self.line_count() - 1);
        self.move_to(self.line_start(row).unwrap_or(0), false, cx);
        self.scroll_to_row(row, cx);
    }

    pub(crate) fn reveal_search_preview(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.select_range(range.clone(), cx);
        self.search_preview = Some(range);
    }
    pub fn caret_to_offset(&mut self, offset: usize, cx: &mut Context<Self>) {
        let row = self.row_for_offset(offset);
        self.move_to(offset, false, cx);
        self.scroll_to_row(row, cx);
    }
    pub fn apply_diff_edits(
        &mut self,
        edits: Vec<rustgit_client::diff_edit::Modification>,
        capture_editor: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read_only {
            return false;
        }
        let result = (|| {
            let selection = self.document.source_selection(&self.selection_state())?;
            let edits = edits
                .into_iter()
                .map(|edit| {
                    Ok(rustgit_client::diff_edit::Modification {
                        range: self.document.source_range(edit.range)?,
                        text: edit.text,
                    })
                })
                .collect::<Result<Vec<_>, DocumentError>>()?;
            self.document.0.state.borrow_mut().replace_batch_in_context(
                edits,
                selection,
                capture_editor,
            )
        })();
        match result {
            Ok(Some(change)) => {
                self.publish_change(change, cx);
                true
            }
            Ok(None) => false,
            Err(error) => self.apply_change(Err(error), cx),
        }
    }
    pub fn with_scroll_events(mut self) -> Self {
        self.scroll_events = true;
        self
    }
    pub fn line_count(&self) -> usize {
        let document = self.document.0.state.borrow();
        if self.document.1.is_none() {
            return document.line_starts().len();
        }
        self.document.range_in(&document).map_or(1, |range| {
            document.row_for_offset(range.end) - document.row_for_offset(range.start) + 1
        })
    }
    pub fn scroll_offset(&self) -> Point<Pixels> {
        self.scroll.offset()
    }
    pub fn scroll_after_layout(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let offset = point(self.scroll.offset().x, y.min(px(0.)));
        self.suppressed_scroll = Some(offset);
        self.scroll.set_offset(offset);
        cx.notify();
    }
    pub fn sync_scroll(&mut self, offset: Point<Pixels>, cx: &mut Context<Self>) {
        let max = self.scroll.max_offset();
        let offset = point(
            offset.x.clamp(-max.width, px(0.)),
            offset.y.clamp(-max.height, px(0.)),
        );
        if self.scroll.offset() != offset {
            self.suppressed_scroll = Some(offset);
            self.scroll.set_offset(offset);
            cx.notify();
        }
    }
    pub fn scroll_to_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let row = row.min(self.line_count().saturating_sub(1));
        self.scroll_to_visual_row(self.visual_row(row), cx);
    }
    pub fn scroll_to_diff_block(&mut self, index: usize, cx: &mut Context<Self>) {
        if let (Some(side), Some(block)) = (self.diff_side, self.diff_blocks.get(index)) {
            let row = self.projection.as_ref().map_or_else(
                || self.visual_row(block.start[side]),
                |projection| projection.block_bounds(block, index, side).start,
            );
            self.scroll_to_visual_row(row, cx);
        }
    }
    fn scroll_to_visual_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let top = self.line_height() * row as f32;
        self.sync_scroll(
            point(
                px(0.),
                -(top - self.scroll.bounds().size.height / 2.).max(px(0.)),
            ),
            cx,
        );
    }
    fn line_start(&self, row: usize) -> Option<usize> {
        let document = self.document.0.state.borrow();
        if self.document.1.is_none() {
            return document.line_starts().get(row).map(|n| *n as usize);
        }
        let Ok(range) = self.document.range_in(&document) else {
            return (row == 0).then_some(0);
        };
        let first = document.row_for_offset(range.start);
        if row > document.row_for_offset(range.end) - first {
            None
        } else if row == 0 {
            Some(0)
        } else {
            document
                .line_starts()
                .get(first + row)
                .map(|n| *n as usize - range.start)
        }
    }
    fn max_columns(&self) -> usize {
        self.document.1.as_ref().map_or_else(
            || self.document.0.state.borrow().max_columns(),
            |fragment| {
                let fragment = fragment.borrow();
                if fragment.range(&self.document.0.state.borrow()).is_ok() {
                    fragment.max_columns()
                } else {
                    "Invalid selection range".len()
                }
            },
        )
    }
    fn displayed_line(&self, row: usize) -> Option<usize> {
        if self.document.1.is_none() {
            return Some(row + 1);
        }
        let document = self.document.0.state.borrow();
        self.document
            .range_in(&document)
            .ok()
            .map(|range| document.row_for_offset(range.start) + row + 1)
    }

    pub(crate) fn selection_state(&self) -> Selection {
        Selection::new(self.selection.clone(), self.anchor).with_caret(self.caret)
    }

    fn publish_change(&mut self, change: Change, cx: &mut Context<Self>) {
        let fragments: Vec<_> = {
            let mut fragments = self.document.0.fragments.borrow_mut();
            fragments.retain(|fragment| fragment.strong_count() > 0);
            fragments
                .iter()
                .filter_map(Weak::upgrade)
                .map(|fragment| {
                    let previous = fragment.borrow().previous_range();
                    fragment
                        .borrow_mut()
                        .follow(&change, &self.document.0.state.borrow());
                    (fragment, previous)
                })
                .collect()
        };
        let selection = self.document.local_selection(&change.selection);
        self.map_file_find(&change);
        self.selection = selection.range;
        self.anchor = selection.anchor;
        self.caret = selection.caret;
        if self
            .document
            .range_in(&self.document.0.state.borrow())
            .is_err()
        {
            self.read_only = true;
        }
        self.marked = None;
        self.lines.clear();
        self.preferred_column = None;
        self.preferred_x = None;
        self.reported_gutter = None;
        if self
            .projection
            .as_ref()
            .is_some_and(|projection| projection.logical_rows() != self.line_count())
        {
            self.projection = None;
        }
        let current = cx.entity().entity_id();
        let views = {
            let mut views = self.document.0.views.borrow_mut();
            views.retain(|view| view.upgrade().is_some());
            views.clone()
        };
        for view in views {
            if let Some(view) = view.upgrade()
                && view.entity_id() != current
            {
                view.update(cx, |editor, cx| {
                    editor.map_file_find(&change);
                    let old = editor.document.1.as_ref().map_or(Some(0), |marker| {
                        fragments
                            .iter()
                            .find(|(fragment, _)| Rc::ptr_eq(marker, fragment))
                            .and_then(|(_, range)| range.as_ref().map(|range| range.start))
                    });
                    let selection = if let Some(start) = old {
                        let local = editor.selection_state();
                        let source = Selection::new(
                            local.range.start + start..local.range.end + start,
                            local.anchor + start,
                        )
                        .with_caret(local.caret + start);
                        let source =
                            change.map_selection(&source, editor.document.0.state.borrow().text());
                        editor.document.local_selection(&source)
                    } else {
                        Selection::caret(0)
                    };
                    editor.selection = selection.range;
                    editor.anchor = selection.anchor;
                    editor.caret = selection.caret;
                    if editor
                        .document
                        .range_in(&editor.document.0.state.borrow())
                        .is_err()
                    {
                        editor.read_only = true;
                    }
                    editor.marked = None;
                    editor.lines.clear();
                    editor.preferred_column = None;
                    editor.preferred_x = None;
                    editor.reported_gutter = None;
                    if editor
                        .projection
                        .as_ref()
                        .is_some_and(|projection| projection.logical_rows() != editor.line_count())
                    {
                        editor.projection = None;
                    }
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    fn apply_change(
        &mut self,
        result: Result<Change, DocumentError>,
        cx: &mut Context<Self>,
    ) -> bool {
        match result {
            Ok(change) => {
                self.publish_change(change, cx);
                true
            }
            Err(DocumentError::Limit) => {
                cx.emit(LimitReached);
                false
            }
            Err(DocumentError::InvalidRange) => false,
        }
    }

    pub fn with_line_numbers(mut self) -> Self {
        self.line_numbers = true;
        self
    }

    pub fn with_line_height(mut self, height: Pixels) -> Self {
        self.custom_line_height = Some(height);
        self
    }

    fn line_height(&self) -> Pixels {
        self.custom_line_height
            .unwrap_or(px(if self.line_numbers { 22. } else { 20. }))
    }

    fn gutter_width(&self) -> Pixels {
        if self.line_numbers {
            let digits = (self
                .displayed_line(self.line_count() - 1)
                .unwrap_or(1)
                .ilog10()
                + 1) as f32;
            if let Some(side) = self.diff_side {
                px(30.
                    + (digits * 7.8).round().max(16.)
                    + if side == 0 || self.diff_can_transfer {
                        16.
                    } else {
                        0.
                    })
            } else if self.search_preview.is_some() {
                px(18. + digits * 8.)
            } else {
                px(59. + digits * 8.)
            }
        } else {
            px(0.)
        }
    }

    fn gutter_bounds(&self, viewport: Bounds<Pixels>) -> Bounds<Pixels> {
        let x = if self.diff_side == Some(0) {
            viewport.right() - self.gutter_width()
        } else {
            viewport.left()
        };
        Bounds::new(
            point(x, viewport.top()),
            size(self.gutter_width(), viewport.size.height),
        )
    }
    fn diff_action_at(&self, position: Point<Pixels>) -> Option<usize> {
        if !self.diff_actions || self.diff_side.is_none() {
            return None;
        }
        let gutter = self.gutter_bounds(self.viewport?);
        if position.x < gutter.left() + px(16.)
            || position.x > gutter.left() + px(32.)
            || !gutter.contains(&position)
        {
            return None;
        }
        let row = self.point_row(position);
        let top = self.bounds?.top() + self.line_height() * self.visual_row(row) as f32;
        if position.y < top || position.y >= top + self.line_height() {
            return None;
        }
        let index = self.diff_blocks.partition_point(|block| {
            block.start[self.diff_side.unwrap()].min(self.line_count() - 1) < row
        });
        self.diff_blocks
            .get(index)
            .filter(|block| block.start[self.diff_side.unwrap()].min(self.line_count() - 1) == row)
            .map(|_| index)
    }

    fn point_row(&self, point: Point<Pixels>) -> usize {
        self.bounds.map_or(0, |bounds| {
            self.logical_row_at_visual(
                ((point.y - bounds.top()) / self.line_height())
                    .floor()
                    .max(0.) as usize,
            )
            .min(self.line_count().saturating_sub(1))
        })
    }
    fn fold_at_point(&self, position: Point<Pixels>) -> Option<usize> {
        let visual = ((position.y - self.bounds?.top()) / self.line_height())
            .floor()
            .max(0.) as usize;
        self.projection
            .as_ref()?
            .fold_at(visual)
            .map(|fold| fold.group as usize)
    }

    fn select_lines(&mut self, anchor: usize, row: usize, cx: &mut Context<Self>) {
        self.break_undo_group();
        let first = anchor.min(row);
        let last = anchor.max(row);
        let start = self.line_start(first).unwrap();
        let end = self
            .line_start(last + 1)
            .unwrap_or_else(|| self.text().len());
        self.selection = start..end;
        self.anchor = if row < anchor { end } else { start };
        self.caret = if row < anchor { start } else { end };
        self.marked = None;
        if self.diagnostics {
            rustgit_client::diagnostic!(
                "EDITOR_LINE_SELECTION first={first} last={last} start={start} end={end}"
            );
        }
        cx.notify();
    }

    fn row_for_offset(&self, offset: usize) -> usize {
        let document = self.document.0.state.borrow();
        if self.document.1.is_none() {
            return document.row_for_offset(offset);
        }
        self.document.range_in(&document).map_or(0, |range| {
            document.row_for_offset(range.start + offset.min(range.len()))
                - document.row_for_offset(range.start)
        })
    }
    fn line_range(&self, row: usize) -> Range<usize> {
        let start = self.line_start(row).unwrap_or(0);
        let end = self
            .line_start(row + 1)
            .map_or_else(|| self.text().len(), |next| next.saturating_sub(1));
        start..end
    }

    fn reveal_caret(&self) {
        let bounds = self.scroll.bounds();
        if bounds.size.height <= px(0.) {
            return;
        }
        let line_height = self.line_height();
        let top = line_height * self.visual_row(self.row_for_offset(self.caret())) as f32;
        let mut offset = self.scroll.offset();
        if top + offset.y < px(0.) {
            offset.y = -top;
        } else if top + line_height + offset.y > bounds.size.height {
            offset.y = bounds.size.height - top - line_height;
        }
        if self.line_numbers {
            let caret = self.caret();
            let row = self.row_for_offset(caret);
            let x = self.cached_line(row).map_or_else(
                || {
                    px(self.text()[self.line_start(row).unwrap()..caret]
                        .graphemes(true)
                        .count() as f32
                        * 8.)
                },
                |(_, start, line)| line.x_for_index(caret.saturating_sub(*start).min(line.len())),
            );
            let width = (bounds.size.width - self.gutter_width() - px(2.)).max(px(1.));
            if x + offset.x < px(0.) {
                offset.x = -x;
            } else if x + offset.x > width {
                offset.x = width - x;
            }
        }
        self.scroll.set_offset(offset);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.document.1.is_some() {
            let end = self.text().len();
            if self.replace(0..end, "", cx) {
                self.scroll.set_offset(point(px(0.), px(0.)));
            }
            return;
        }
        let result = self
            .document
            .0
            .state
            .borrow_mut()
            .set_text(String::new(), Selection::caret(0));
        if self.apply_change(result, cx) {
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
    }
    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
        self.document.2 = read_only;
    }

    pub(crate) fn is_multiline(&self) -> bool {
        self.multiline
    }

    pub(crate) fn toggle_search_input_mode(&mut self, cx: &mut Context<Self>) {
        self.multiline = !self.multiline;
        if !self.multiline && self.line_count() > 1 {
            let single_line = self.text().replace('\n', " ");
            self.set_text(single_line, false, cx);
        }
        cx.notify();
    }
    pub fn caret_to_end(&mut self, cx: &mut Context<Self>) {
        let end = self.text().len();
        self.move_to(end, false, cx);
    }
    pub fn caret_to_start(&mut self, cx: &mut Context<Self>) {
        self.move_to(0, false, cx);
    }
    pub fn set_text(&mut self, text: String, select_all: bool, cx: &mut Context<Self>) {
        if self.document.1.is_some() {
            let end = self.text().len();
            if self.replace(0..end, &text, cx) && select_all {
                self.anchor = 0;
                let end = self.text().len();
                self.selection = 0..end;
                self.caret = end;
            }
            return;
        }
        let end = text.len();
        let selection = if select_all {
            Selection::new(0..end, 0)
        } else {
            Selection::caret(end)
        };
        let result = self.document.0.state.borrow_mut().set_text(text, selection);
        self.apply_change(result, cx);
    }
    pub fn transform_text(&mut self, transform: fn(&str) -> String, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return;
        }
        let (text, selection) = {
            let current = self.text();
            let text = transform(&current);
            if text == *current {
                return;
            }
            let map = |offset: usize| {
                let mut next = transform(&current[..offset]).len().min(text.len());
                while !text.is_char_boundary(next) {
                    next -= 1;
                }
                next
            };
            let selection = Selection::new(
                map(self.selection.start)..map(self.selection.end),
                map(self.anchor),
            )
            .with_caret(map(self.caret));
            (text, selection)
        };
        if self.document.1.is_some() {
            let end = self.text().len();
            if self.replace(0..end, &text, cx) {
                self.selection = selection.range;
                self.anchor = selection.anchor;
                self.caret = selection.caret;
            }
            return;
        }
        let result = self.document.0.state.borrow_mut().set_text(text, selection);
        self.apply_change(result, cx);
    }
    pub fn reload_file(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        if self.marked.is_some() || self.document.1.is_some() {
            return false;
        }
        let offset = self.scroll.offset();
        let result = self
            .document
            .0
            .state
            .borrow_mut()
            .reload(text, self.selection_state());
        let changed = self.apply_change(result, cx);
        self.scroll.set_offset(offset);
        changed
    }

    fn caret(&self) -> usize {
        self.caret
    }
    pub fn replace_document(&mut self, text: &str, cx: &mut Context<Self>) {
        let end = self.text().len();
        self.replace(0..end, text, cx);
    }
    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.restore_history(false, cx);
    }
    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.restore_history(true, cx);
    }
    fn restore_history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if self.diagnostics {
            rustgit_client::diagnostic!(
                "EDITOR_HISTORY request redo={} caret={} selection={}..{}",
                redo,
                self.caret,
                self.selection.start,
                self.selection.end
            );
        }
        let result = (|| {
            let current = self.document.source_selection(&self.selection_state())?;
            let view = self.document.range_in(&self.document.0.state.borrow())?;
            let mut document = self.document.0.state.borrow_mut();
            let outside_view = document.history_selection(redo).is_some_and(|target| {
                target.range.start < view.start
                    || target.range.end > view.end
                    || target.caret < view.start
                    || target.caret > view.end
            });
            document.history(
                redo,
                &current,
                self.history_transparent || !self.is_file || outside_view,
            )
        })();
        match result {
            Ok(Some(HistoryOutcome::Selection(selection))) => {
                let selection = self.document.local_selection(&selection);
                self.selection = selection.range;
                self.anchor = selection.anchor;
                self.caret = selection.caret;
                self.marked = None;
                if self.diagnostics {
                    self.trace_history(true, redo);
                }
                self.selection_changed(cx);
            }
            Ok(Some(HistoryOutcome::Change(change))) => {
                if self.diagnostics && !redo {
                    rustgit_client::diagnostic!("EDITOR_UNDO reload={}", change.reload);
                }
                self.publish_change(change, cx);
                self.reveal_caret();
                if self.diagnostics {
                    self.trace_history(false, redo);
                }
            }
            Ok(None) => {}
            Err(DocumentError::Limit) => cx.emit(LimitReached),
            Err(DocumentError::InvalidRange) => {}
        }
    }

    fn trace_history(&self, selection_only: bool, redo: bool) {
        let hash: String = rustgit_client::editor_file::hash(&self.text())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        rustgit_client::diagnostic!(
            "EDITOR_HISTORY selection_only={} redo={} caret={} selection={}..{} sha256={}",
            selection_only,
            redo,
            self.caret,
            self.selection.start,
            self.selection.end,
            hash
        );
    }

    fn move_to(&mut self, offset: usize, extend: bool, cx: &mut Context<Self>) {
        self.break_undo_group();
        let offset = offset.min(self.text().len());
        if !extend {
            self.anchor = offset;
        }
        self.selection = self.anchor.min(offset)..self.anchor.max(offset);
        self.caret = offset;
        self.selection_changed(cx);
    }
    fn selection_changed(&mut self, cx: &mut Context<Self>) {
        self.preferred_column = None;
        self.preferred_x = None;
        let row = self.row_for_offset(self.caret);
        if let Some(projection) = &self.projection
            && let ProjectedRow::Fold { group, .. } =
                projection.row(projection.logical_to_visual(row))
        {
            cx.emit(FoldRequested {
                group,
                row: Some(row),
            });
        }
        self.reveal_caret();
        cx.notify();
    }
    fn previous(&self) -> usize {
        self.text()
            .grapheme_indices(true)
            .rev()
            .find(|(i, _)| *i < self.caret())
            .map_or(0, |(i, _)| i)
    }
    fn next(&self) -> usize {
        self.text()
            .grapheme_indices(true)
            .find(|(i, _)| *i > self.caret())
            .map_or(self.text().len(), |(i, _)| i)
    }
    pub(crate) fn replace(
        &mut self,
        range: Range<usize>,
        value: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.replace_command(range, value, None, cx)
    }

    pub fn break_undo_group(&self) {
        self.document.0.state.borrow_mut().break_undo_group();
    }

    fn replace_command(
        &mut self,
        range: Range<usize>,
        value: &str,
        command: Option<Command>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read_only {
            return false;
        }
        if range.is_empty() && value.is_empty() {
            self.break_undo_group();
            return false;
        }
        let value = if self.multiline {
            value.replace("\r\n", "\n")
        } else {
            value.replace(['\n', '\r'], " ")
        };
        let result = (|| {
            let range = self.document.source_range(range)?;
            let selection = self.document.source_selection(&self.selection_state())?;
            let mut document = self.document.0.state.borrow_mut();
            if let Some(command) = command {
                document.replace_command(range, value, selection, command)
            } else {
                document.replace(range, value, selection)
            }
        })();
        if self.apply_change(result, cx) {
            self.reveal_caret();
            true
        } else {
            false
        }
    }

    fn indent(&mut self, _: &Indent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline || self.read_only {
            cx.propagate();
            return;
        }
        self.indent_lines(false, cx);
    }
    fn unindent(&mut self, _: &Unindent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline || self.read_only {
            cx.propagate();
            return;
        }
        self.indent_lines(true, cx);
    }
    fn indent_lines(&mut self, outdent: bool, cx: &mut Context<Self>) -> bool {
        if self.read_only || !self.multiline {
            return false;
        }
        let selection = self.selection_state();
        if outdent
            || rustgit_client::editor_indent::block_selection(&self.text(), selection.range.clone())
        {
            let result = (|| {
                let view = self.document.range_in(&self.document.0.state.borrow())?;
                self.document
                    .0
                    .state
                    .borrow_mut()
                    .indent_view(view, selection, outdent)
            })();
            return match result {
                Ok(Some(change)) => {
                    self.publish_change(change, cx);
                    self.reveal_caret();
                    true
                }
                Ok(None) => false,
                Err(error) => self.apply_change(Err(error), cx),
            };
        }
        let caret = self.selection.start;
        let start = self.text()[..caret]
            .rfind('\n')
            .map_or(0, |offset| offset + 1);
        let column = self.text()[start..caret]
            .chars()
            .fold(0, |column, character| {
                if character == '\t' {
                    column + 4 - column % 4
                } else {
                    column + 1
                }
            });
        let spaces = " ".repeat(4 - column % 4);
        self.replace_command(self.selection.clone(), &spaces, Some(Command::Tab), cx)
    }
    fn point_index(&self, point: Point<Pixels>) -> usize {
        let Some(bounds) = self.bounds else {
            return 0;
        };
        let row = self.point_row(point);
        self.cached_line(row)
            .map_or(self.line_start(row).unwrap(), |(_, offset, line)| {
                offset + line.closest_index_for_x(point.x - bounds.left())
            })
            .min(self.text().len())
    }
    fn word_at_point(&self, point: Point<Pixels>) -> Range<usize> {
        let row = self.point_row(point);
        let range = self.line_range(row);
        let offset = self.bounds.zip(self.cached_line(row)).map_or(
            range.start,
            |(bounds, (_, start, line))| {
                let x = point.x - bounds.left();
                if x < px(0.) {
                    *start
                } else {
                    *start + line.index_for_x(x).unwrap_or(line.len())
                }
            },
        );
        let text = self.text();
        let line = &text[range.clone()];
        let index = offset.clamp(range.start, range.end) - range.start;
        let Some((at, part)) = line
            .grapheme_indices(true)
            .take_while(|(at, _)| *at <= index)
            .last()
        else {
            return range.start..range.start;
        };
        let word = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
        let mut start = at;
        let mut end = at + part.len();
        if part.starts_with(word) {
            start -= line[..start]
                .chars()
                .rev()
                .take_while(|&ch| word(ch))
                .map(char::len_utf8)
                .sum::<usize>();
            end += line[end..]
                .chars()
                .take_while(|&ch| word(ch))
                .map(char::len_utf8)
                .sum::<usize>();
        }
        range.start + start..range.start + end
    }
    fn vertical(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.vertical_select(delta, false, cx);
    }
    fn vertical_select(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        let caret = self.caret();
        let row = self.row_for_offset(caret);
        let target = row
            .saturating_add_signed(delta)
            .min(self.line_count().saturating_sub(1));
        let mut column = self.preferred_column;
        let mut offset = nav::vertical(&self.text(), caret, delta > 0, &mut column);
        let x = self.preferred_x.or_else(|| {
            self.cached_line(row).map(|(_, start, line)| {
                line.x_for_index(caret.saturating_sub(*start).min(line.len()))
            })
        });
        if target != row
            && let Some(x) = x
            && let Some((_, start, line)) = self.cached_line(target)
        {
            offset = *start + line.closest_index_for_x(x);
        }
        self.move_to(offset, extend, cx);
        self.preferred_column = column;
        self.preferred_x = x;
    }
    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        let range = if self.selection.is_empty() {
            self.previous()..self.caret()
        } else {
            self.selection.clone()
        };
        let command = if self.selection.is_empty() && self.text()[range.clone()].contains('\n') {
            None
        } else {
            Some(Command::Delete)
        };
        self.replace_command(range, "", command, cx);
    }
    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        let range = if self.selection.is_empty() {
            self.caret()..self.next()
        } else {
            self.selection.clone()
        };
        let command = if self.selection.is_empty() && self.text()[range.clone()].contains('\n') {
            None
        } else {
            Some(Command::Delete)
        };
        self.replace_command(range, "", command, cx);
    }
    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(
            if self.selection.is_empty() {
                self.previous()
            } else {
                self.selection.start
            },
            false,
            cx,
        );
    }
    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(
            if self.selection.is_empty() {
                self.next()
            } else {
                self.selection.end
            },
            false,
            cx,
        );
    }
    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.previous(), true, cx);
    }
    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.next(), true, cx);
    }
    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, cx);
    }
    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, cx);
    }
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.anchor = 0;
        let end = self.text().len();
        self.move_to(end, true, cx);
    }
    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.line_home(false, cx);
    }
    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.line_end(false, cx);
    }
    fn line_home(&mut self, extend: bool, cx: &mut Context<Self>) {
        let target = if self.multiline {
            nav::home(&self.text(), self.caret())
        } else {
            0
        };
        self.move_to(target, extend, cx);
    }
    fn line_end(&mut self, extend: bool, cx: &mut Context<Self>) {
        let target = if self.multiline {
            nav::end(&self.text(), self.caret())
        } else {
            self.text().len()
        };
        self.move_to(target, extend, cx);
    }
    fn word_target(&self, kind: nav::Word) -> Option<usize> {
        if self.document.language() == Some(Language::Rust) {
            let document = self.document.0.state.borrow();
            let view = self.document.range_in(&document).ok()?;
            let point = view.start + self.caret();
            let target = nav::WordQuery::new(document.text(), point, kind).rust();
            Some(target.clamp(view.start, view.end) - view.start)
        } else {
            Some(nav::WordQuery::new(&self.text(), self.caret(), kind).plain())
        }
    }
    fn word_move(&mut self, kind: nav::Word, extend: bool, cx: &mut Context<Self>) {
        self.break_undo_group();
        if let Some(target) = self.word_target(kind)
            && target != self.caret()
        {
            self.move_to(target, extend, cx);
        }
    }
    fn word_delete(&mut self, kind: nav::Word, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let range = if self.selection.is_empty() {
            let Some(target) = self.word_target(kind) else {
                return;
            };
            self.caret().min(target)..self.caret().max(target)
        } else {
            self.selection.clone()
        };
        if !range.is_empty() {
            self.replace_command(range, "", Some(Command::Delete), cx);
        }
    }
    fn next_word(&mut self, _: &NextWord, _: &mut Window, cx: &mut Context<Self>) {
        self.word_move(nav::Word::Next, false, cx);
    }
    fn previous_word(&mut self, _: &PreviousWord, _: &mut Window, cx: &mut Context<Self>) {
        self.word_move(nav::Word::Previous, false, cx);
    }
    fn select_next_word(&mut self, _: &SelectNextWord, _: &mut Window, cx: &mut Context<Self>) {
        self.word_move(nav::Word::Next, true, cx);
    }
    fn select_previous_word(
        &mut self,
        _: &SelectPreviousWord,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.word_move(nav::Word::Previous, true, cx);
    }
    fn delete_next_word(&mut self, _: &DeleteNextWord, _: &mut Window, cx: &mut Context<Self>) {
        self.word_delete(nav::Word::DeleteNext, cx);
    }
    fn delete_previous_word(
        &mut self,
        _: &DeletePreviousWord,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.word_delete(nav::Word::DeletePrevious, cx);
    }
    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.line_home(true, cx);
    }
    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.line_end(true, cx);
    }
    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical_select(-1, true, cx);
    }
    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical_select(1, true, cx);
    }
    fn document_start(&mut self, _: &DocumentStart, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, false, cx);
    }
    fn document_end(&mut self, _: &DocumentEnd, _: &mut Window, cx: &mut Context<Self>) {
        let end = self.text().len();
        self.move_to(end, false, cx);
    }
    fn select_document_start(
        &mut self,
        _: &SelectDocumentStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(0, true, cx);
    }
    fn select_document_end(
        &mut self,
        _: &SelectDocumentEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = self.text().len();
        self.move_to(end, true, cx);
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        self.break_undo_group();
        if !self.selection.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.text()[self.selection.clone()].to_owned(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, window, cx);
        self.replace(self.selection.clone(), "", cx);
    }
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        self.break_undo_group();
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.replace(self.selection.clone(), &text, cx);
        }
    }
    fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            self.replace(self.selection.clone(), "\n", cx);
        } else {
            cx.emit(Submitted);
        }
    }
    fn offset_from_utf16(&self, offset: usize) -> usize {
        let text = self.text();
        if text
            .as_bytes()
            .get(..offset)
            .is_some_and(|prefix| prefix.is_ascii())
        {
            return offset;
        }
        let mut count = 0;
        for (i, ch) in text.char_indices() {
            if count >= offset {
                return i;
            }
            count += ch.len_utf16();
        }
        text.len()
    }
    fn to_utf16(&self, offset: usize) -> usize {
        let text = self.text();
        let prefix = &text[..offset];
        if prefix.is_ascii() {
            offset
        } else {
            prefix.encode_utf16().count()
        }
    }
    fn utf8_range(&self, range: Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
    fn utf16_range(&self, range: Range<usize>) -> Range<usize> {
        self.to_utf16(range.start)..self.to_utf16(range.end)
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.utf8_range(range);
        *actual = Some(self.utf16_range(range.clone()));
        Some(self.text()[range].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16_range(self.selection.clone()),
            reversed: self.anchor == self.selection.end,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|r| self.utf16_range(r))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if std::env::var_os("RUSTGIT_INPUT_DIAGNOSTICS").is_some() {
            rustgit_client::diagnostic!(
                "INPUT_REPLACE multiline={} read_only={} bytes={}",
                self.multiline,
                self.read_only,
                text.len()
            );
        }
        let command = (range.is_none() && self.marked.is_none()).then_some(Command::Typing);
        let range = range
            .map(|r| self.utf8_range(r))
            .or(self.marked.clone())
            .unwrap_or(self.selection.clone());
        self.replace_command(range, text, command, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|r| self.utf8_range(r))
            .or(self.marked.clone())
            .unwrap_or(self.selection.clone());
        let start = range.start;
        if !self.replace(range, text, cx) {
            return;
        }
        self.marked = (!text.is_empty()).then_some(start..self.caret());
        if let Some(selected) = selected {
            let start16 = self.to_utf16(start);
            self.selection = self.utf8_range(start16 + selected.start..start16 + selected.end);
            self.anchor = self.selection.start;
            self.caret = self.selection.end;
        }
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let bounds = self.bounds?;
        let range = self.utf8_range(range);
        let row = self
            .lines
            .iter()
            .rposition(|(_, offset, _)| *offset <= range.start)?;
        let (logical, offset, line) = &self.lines[row];
        Some(Bounds::new(
            point(
                bounds.left() + line.x_for_index(range.start - offset),
                bounds.top() + self.line_height() * self.visual_row(*logical) as f32,
            ),
            size(px(2.), self.line_height()),
        ))
    }
    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.to_utf16(self.point_index(point)))
    }
}

struct EditorElement(Entity<Editor>);
struct EditorPaint {
    first: usize,
    lines: Vec<(usize, usize, ShapedLine)>,
    numbers: Vec<ShapedLine>,
    visual_rows: Range<usize>,
    viewport: Bounds<Pixels>,
    actions: Vec<(usize, Bounds<Pixels>, Hitbox)>,
    folds: Vec<(usize, Bounds<Pixels>, Hitbox)>,
}

fn paint_fold_wave(bounds: Bounds<Pixels>, hovered: bool, window: &mut Window) {
    let center = bounds.top() + bounds.size.height / 2.;
    let upper = center - px(3.);
    let lower = center + px(3.);
    let mut path = PathBuilder::stroke(px(if hovered { 2. } else { 1. }));
    let mut x = bounds.left();
    let mut previous = point(x, upper);
    path.move_to(previous);
    while x < bounds.right() {
        for (end_y, control_y) in [
            (center, upper),
            (lower, lower),
            (center, lower),
            (upper, upper),
        ] {
            let control = point(x + px(2.), control_y);
            let end = point(x + px(4.), end_y);
            path.cubic_bezier_to(
                end,
                previous + (control - previous) * (2. / 3.),
                end + (control - end) * (2. / 3.),
            );
            previous = end;
            x += px(4.);
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, rgb(0x5a5d63));
    }
}
impl IntoElement for EditorElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = EditorPaint;
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        let editor = self.0.read(cx);
        style.size.width = relative(1.).into();
        style.min_size.width =
            (px(editor.max_columns() as f32 * 8.) + editor.gutter_width()).into();
        let rows = editor.projection.as_ref().map_or_else(
            || editor.line_count(),
            |projection| projection.visual_rows(),
        );
        style.size.height = (editor.line_height() * rows as f32).into();
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let editor = self.0.read(cx);
        let placeholder = editor.text().is_empty();
        let style = window.text_style();
        let clip = window.content_mask().bounds;
        let line_height = editor.line_height();
        let total = editor.projection.as_ref().map_or_else(
            || editor.line_count(),
            |projection| projection.visual_rows(),
        );
        let first_visual =
            (((clip.top() - bounds.top()) / line_height).floor().max(0.) as usize).min(total);
        let last = (((clip.bottom() - bounds.top()) / line_height)
            .ceil()
            .max(0.) as usize
            + 1)
        .min(total);
        let visual_rows = first_visual..last.max(first_visual);
        let first = editor.logical_row_at_visual(first_visual);
        let rows = visual_rows.clone().filter_map(|visual| {
            match editor
                .projection
                .as_ref()
                .map_or(ProjectedRow::Text(visual), |projection| {
                    projection.row(visual)
                }) {
                ProjectedRow::Text(row) if row < editor.line_count() => Some(row),
                _ => None,
            }
        });
        let lines: Vec<_> = rows
            .map(|row| {
                let range = editor.line_range(row);
                let part = if placeholder {
                    editor.placeholder.as_ref()
                } else {
                    &editor.text()[range.clone()]
                };
                let run = TextRun {
                    len: part.len(),
                    font: style.font(),
                    color: if placeholder {
                        rgb(0x73767c).into()
                    } else {
                        style.color
                    },
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let runs = if placeholder {
                    vec![run]
                } else {
                    editor.syntax_runs(range.clone(), run)
                };
                let line =
                    window
                        .text_system()
                        .shape_line(part.to_owned().into(), px(13.), &runs, None);
                (row, range.start, line)
            })
            .collect();
        let numbers = if editor.line_numbers {
            let active = editor.row_for_offset(editor.caret());
            lines
                .iter()
                .map(|(row, _, _)| {
                    let text = editor
                        .displayed_line(*row)
                        .map_or_else(String::new, |line| line.to_string());
                    let run = TextRun {
                        len: text.len(),
                        font: style.font(),
                        color: rgb(if *row == active { 0xaeb4bc } else { 0x868a91 }).into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    window
                        .text_system()
                        .shape_line(text.into(), px(13.), &[run], None)
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut actions = Vec::new();
        let folds = editor
            .projection
            .as_ref()
            .map_or_else(Vec::new, |projection| {
                projection
                    .visible_folds(visual_rows.clone())
                    .map(|fold| {
                        let rect = Bounds::new(
                            point(clip.left(), bounds.top() + line_height * fold.visual as f32),
                            size(clip.size.width, line_height),
                        );
                        (
                            fold.group as usize,
                            rect,
                            window.insert_hitbox(rect, HitboxBehavior::Normal),
                        )
                    })
                    .collect()
            });
        if editor.diff_actions
            && let Some(side) = editor.diff_side
        {
            let gutter = editor.gutter_bounds(clip);
            let begin = editor
                .diff_blocks
                .partition_point(|block| block.start[side].min(editor.line_count() - 1) < first);
            for (index, block) in editor.diff_blocks.iter().enumerate().skip(begin) {
                let row = block.start[side].min(editor.line_count() - 1);
                let visual = editor.visual_row(row);
                if visual >= last {
                    break;
                }
                if visual < first_visual {
                    continue;
                }
                let rect = Bounds::new(
                    point(
                        gutter.left() + px(16.),
                        bounds.top() + editor.line_height() * visual as f32 + px(4.),
                    ),
                    size(px(14.), px(14.)),
                );
                let hitbox = window.insert_hitbox(rect, HitboxBehavior::Normal);
                actions.push((index, rect, hitbox));
            }
        }
        EditorPaint {
            first,
            lines,
            numbers,
            visual_rows,
            viewport: clip,
            actions,
            folds,
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let editor = self.0.read(cx);
        let caret = editor.caret();
        let selection = editor.selection.clone();
        let project_preview = editor.search_preview.is_some();
        let preview_selected = editor.search_preview.as_ref() == Some(&selection);
        let search_matches = editor.find_highlights();
        let focus = editor.focus.clone();
        let show_caret = editor.show_caret;
        let empty = editor.text().is_empty();
        let line_numbers = editor.line_numbers;
        let line_height = editor.line_height();
        let gutter = editor.gutter_width();
        let mirrored = editor.diff_side == Some(0);
        let is_diff = editor.diff_side.is_some();
        let compare_inline = if editor.word_diff {
            word_changes
        } else {
            inline_changes
        };
        let diagnostics = editor.diagnostics;
        let text_bounds = Bounds::new(
            point(
                bounds.left() + if mirrored { px(12.) } else { gutter },
                bounds.top(),
            ),
            size((bounds.size.width - gutter).max(px(0.)), bounds.size.height),
        );
        let active_row = editor.row_for_offset(caret);
        let fold_hover = editor.fold_hover;
        let diff_blocks = editor.diff_blocks.clone();
        let projection = editor.projection.clone();
        let visual_row = |row| {
            projection
                .as_ref()
                .map_or(row, |projection| projection.logical_to_visual(row))
        };
        let block_bounds = |block: &Block, index, side| {
            projection.as_ref().map_or_else(
                || block.lines(side),
                |projection| projection.block_bounds(block, index, side),
            )
        };
        let diff_side = editor.diff_side.unwrap_or(0);
        let peer = editor.diff_peer.as_ref().and_then(|(peer, revisions)| {
            if editor.revision() != revisions[diff_side] {
                return None;
            }
            let peer = peer.upgrade()?;
            (peer.read(cx).revision() == revisions[1 - diff_side]).then_some(peer)
        });
        let gutter_bounds = editor.gutter_bounds(state.viewport);
        let EditorPaint {
            first,
            lines,
            numbers,
            visual_rows,
            viewport,
            actions,
            folds,
        } = state;
        window.handle_input(
            &focus,
            ElementInputHandler::new(text_bounds, self.0.clone()),
            cx,
        );
        if let Some(projection) = &projection {
            for padding in projection.visible_padding(visual_rows.clone()) {
                let rect = Bounds::new(
                    point(
                        viewport.left(),
                        bounds.top() + line_height * padding.start as f32,
                    ),
                    size(viewport.size.width, line_height * padding.rows as f32),
                );
                window.paint_quad(fill(rect, rgb(0x191a1c)));
                if let Some(block) = diff_blocks.get(padding.block as usize)
                    && block.kind() != rustgit_client::diff::RowKind::Changed
                {
                    let color: Hsla = rgb(block.color()).into();
                    window.paint_quad(fill(rect, color.opacity(200. / 255.)));
                }
            }
        }
        for (row, offset, line) in lines.iter() {
            let origin = point(
                text_bounds.left(),
                bounds.top() + line_height * visual_row(*row) as f32,
            );
            let row_index = *row;
            let block = diff_blocks
                .get(diff_blocks.partition_point(|block| block.end[diff_side] <= row_index))
                .filter(|block| block.start[diff_side] <= row_index);
            if let Some(block) = block {
                window.paint_quad(fill(
                    Bounds::new(
                        point(viewport.left(), origin.y),
                        size(viewport.size.width, line_height),
                    ),
                    rgb(block.line_color()),
                ));
                if let Some(peer) = peer.as_ref()
                    && block.kind() == RowKind::Changed
                {
                    let peer_side = 1 - diff_side;
                    let peer_row = row_index - block.start[diff_side] + block.start[peer_side];
                    if peer_row < block.end[peer_side] {
                        let peer = peer.read(cx);
                        let peer_text = peer.text();
                        let other = &peer_text[peer.line_range(peer_row)];
                        let current = line.text.as_ref();
                        let (spans, color) = if mirrored {
                            let [removed, _] = compare_inline(current, other);
                            (removed, INLINE_DELETE_COLOR)
                        } else {
                            let [_, added] = compare_inline(other, current);
                            (added, INLINE_INSERT_COLOR)
                        };
                        for span in spans {
                            let start = line.x_for_index(span.start);
                            let end = line.x_for_index(span.end);
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(origin.x + start, origin.y),
                                    size(end - start, line_height),
                                ),
                                rgb(color),
                            ));
                        }
                    }
                }
            } else if line_numbers && selection.is_empty() && *row == active_row {
                window.paint_quad(fill(
                    Bounds::new(
                        point(viewport.left(), origin.y),
                        size(viewport.size.width, line_height),
                    ),
                    rgb(0x1e1f22),
                ));
            }
            let end = offset + line.len();
            if !empty && selection.start < end && selection.end > *offset {
                let x1 = line.x_for_index(selection.start.saturating_sub(*offset).min(line.len()));
                let x2 = line.x_for_index(selection.end.saturating_sub(*offset).min(line.len()));
                window.paint_quad(fill(
                    Bounds::new(point(origin.x + x1, origin.y), size(x2 - x1, line_height)),
                    rgb(if preview_selected { 0x365846 } else { 0x2e4d89 }),
                ));
            }
            if let Some(matches) = &search_matches {
                let first = matches
                    .partition_point(|matched| matched.end <= *offset && matched.start < *offset);
                for matched in matches[first..]
                    .iter()
                    .take_while(|matched| matched.start <= end)
                {
                    let start =
                        line.x_for_index(matched.start.saturating_sub(*offset).min(line.len()));
                    let stop =
                        line.x_for_index(matched.end.saturating_sub(*offset).min(line.len()));
                    let current = *matched == selection;
                    window.paint_quad(fill(
                        Bounds::new(
                            point(origin.x + start, origin.y + px(2.)),
                            size((stop - start).max(px(2.)), line_height - px(4.)),
                        ),
                        rgb(if current { 0x465776 } else { 0x886c32 }),
                    ));
                }
            }
            let _ = line.paint(origin, line_height, window, cx);
            if show_caret
                && focus.is_focused(window)
                && selection.is_empty()
                && (empty || caret >= *offset && caret <= end)
            {
                let x = if empty {
                    px(0.)
                } else {
                    line.x_for_index(caret - offset)
                };
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + x, origin.y + px(2.)),
                        size(px(1.), px(16.)),
                    ),
                    rgb(0xced0d6),
                ));
            }
        }
        if line_numbers {
            window.paint_quad(fill(gutter_bounds, rgb(0x191a1c)));
            for (index, block) in diff_blocks
                .iter()
                .enumerate()
                .skip(diff_blocks.partition_point(|block| block.end[diff_side] < *first))
            {
                let span = block_bounds(block, index, diff_side);
                if span.start > visual_rows.end {
                    break;
                }
                let top = bounds.top() + line_height * span.start as f32;
                let bottom = bounds.top() + line_height * span.end as f32;
                if bottom > top {
                    window.paint_quad(fill(
                        Bounds::new(point(gutter_bounds.left(), top), size(gutter, bottom - top)),
                        rgb(block.color()),
                    ));
                }
            }
            if let Some(projection) = &projection {
                for padding in projection.visible_padding(visual_rows.clone()) {
                    let rect = Bounds::new(
                        point(
                            gutter_bounds.left(),
                            bounds.top() + line_height * padding.start as f32,
                        ),
                        size(gutter, line_height * padding.rows as f32),
                    );
                    window.paint_quad(fill(rect, rgb(0x191a1c)));
                    if let Some(block) = diff_blocks.get(padding.block as usize)
                        && block.kind() != rustgit_client::diff::RowKind::Changed
                    {
                        let color: Hsla = rgb(block.color()).into();
                        window.paint_quad(fill(rect, color.opacity(200. / 255.)));
                    }
                }
            }
            let active_block = diff_blocks
                .get(diff_blocks.partition_point(|block| block.end[diff_side] <= active_row));
            if selection.is_empty()
                && !active_block.is_some_and(|block| block.lines(diff_side).contains(&active_row))
            {
                window.paint_quad(fill(
                    Bounds::new(
                        point(
                            gutter_bounds.left(),
                            bounds.top() + line_height * visual_row(active_row) as f32,
                        ),
                        size(gutter, line_height),
                    ),
                    rgb(0x1e1f22),
                ));
            }
            window.paint_quad(fill(
                Bounds::new(
                    point(
                        if mirrored {
                            gutter_bounds.left()
                        } else {
                            viewport.left() + gutter - px(4.)
                        },
                        viewport.top(),
                    ),
                    size(px(1.), viewport.size.height),
                ),
                rgb(0x303238),
            ));
            for ((row, _, _), number) in lines.iter().zip(numbers.iter()) {
                let origin = point(
                    if is_diff {
                        gutter_bounds.right() - px(16.) - number.width
                    } else if project_preview {
                        viewport.left() + gutter - px(9.) - number.width
                    } else {
                        viewport.left() + gutter - px(45.) - number.width
                    },
                    bounds.top() + line_height * visual_row(*row) as f32,
                );
                let _ = number.paint(origin, line_height, window, cx);
            }
            for block in diff_blocks
                .iter()
                .skip(diff_blocks.partition_point(|block| block.end[diff_side] < *first))
            {
                if visual_row(block.start[diff_side]) > visual_rows.end {
                    break;
                }
                if projection.is_none() && block.start[diff_side] == block.end[diff_side] {
                    let y = bounds.top() + line_height * visual_row(block.start[diff_side]) as f32;
                    window.paint_quad(fill(
                        Bounds::new(
                            point(viewport.left(), y - px(1.)),
                            size(viewport.size.width, px(2.)),
                        ),
                        rgb(block.color()),
                    ));
                }
            }
            for (index, rect, hitbox) in actions.iter() {
                let append = window.modifiers().control
                    && diff_blocks[*index].kind() == rustgit_client::diff::RowKind::Changed;
                let _ = window.paint_svg(
                    *rect,
                    (match (diff_side, append) {
                        (1, true) => "diff-append-right",
                        (1, false) => "diff-accept-right",
                        (_, true) => "diff-append",
                        (_, false) => "diff-accept",
                    })
                    .into(),
                    TransformationMatrix::default(),
                    rgb(0xced0d6).into(),
                    cx,
                );
                window.set_cursor_style(CursorStyle::PointingHand, hitbox);
            }
        }
        for (group, rect, hitbox) in folds.iter() {
            paint_fold_wave(*rect, fold_hover == Some(*group), window);
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        let focused = focus.is_focused(window);
        let fold_diagnostics: Vec<_> = if diagnostics {
            folds
                .iter()
                .map(|(group, rect, _)| (*group, *rect))
                .collect()
        } else {
            Vec::new()
        };
        let action_diagnostics: Vec<_> = if diagnostics {
            actions
                .iter()
                .map(|(index, rect, _)| (*index, *rect))
                .collect()
        } else {
            Vec::new()
        };
        let handle = crate::modal::native_handle(window);
        self.0.update(cx, |editor, cx| {
            if editor.diagnostics && editor.reported_input_focus != Some(focused) {
                rustgit_client::diagnostic!("EDITOR_INPUT focused={} read_only={} hwnd={}", focused, editor.read_only, handle);
                editor.reported_input_focus = Some(focused);
            }
            if editor.diagnostics
                && editor.line_count() > 5000
                && editor.reported_row != Some(*first)
            {
                rustgit_client::diagnostic!(
                    "EDITOR rows={} shaped={} first_row={first}",
                    editor.line_count(),
                    lines.len()
                );
                editor.reported_row = Some(*first);
            }
            let reported = (*viewport, editor.line_count(), *first, text_bounds.left());
            if editor.line_numbers && editor.diagnostics && editor.reported_gutter != Some(reported) {
                rustgit_client::diagnostic!(
                    "EDITOR_GUTTER x={} y={} width={} line_height={} first_row={} first_y={} rows={} shaped={} text_x={} hwnd={}",
                    f32::from(viewport.left()), f32::from(viewport.top()), f32::from(gutter),
                    f32::from(line_height), first, f32::from(bounds.top() + line_height * visual_row(*first) as f32),
                    editor.line_count(), numbers.len(), f32::from(text_bounds.left()), handle
                );
                editor.reported_gutter = Some(reported);
                for (index, rect) in &action_diagnostics {
                    rustgit_client::diagnostic!("EDITOR_DIFF_ACTION index={} x={} y={} width={} height={} hwnd={}", index, f32::from(rect.left()), f32::from(rect.top()), f32::from(rect.size.width), f32::from(rect.size.height), handle);
                }
                for (group, rect) in &fold_diagnostics {
                    rustgit_client::diagnostic!("EDITOR_FOLD group={} x={} y={} width={} hwnd={} read_only={}", group, f32::from(rect.left()), f32::from(rect.top()), f32::from(rect.size.width), handle, editor.read_only);
                }
            }
            editor.lines = std::mem::take(lines);
            editor.bounds = Some(text_bounds);
            editor.viewport = Some(*viewport);
            if editor.scroll_events {
                let offset = editor.scroll.offset();
                let previous = editor.observed_scroll.replace(offset);
                let suppressed = editor.suppressed_scroll.take() == Some(offset);
                if let Some(previous) = previous
                    && previous != offset
                {
                    if editor.diagnostics {
                        rustgit_client::diagnostic!(
                            "EDITOR_SCROLL read_only={} x={} y={} height={} line_height={} suppressed={}",
                            editor.read_only, f32::from(-offset.x), f32::from(-offset.y),
                            f32::from(viewport.size.height), f32::from(line_height), suppressed
                        );
                    }
                    if !suppressed {
                        cx.emit(Scrolled {
                            previous, offset,
                            height: viewport.size.height,
                            line_height,
                            empty,
                        });
                    }
                }
            }
        });
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let diff_hint = self
            .diff_hover
            .filter(|_| self.diff_actions)
            .and_then(|index| self.diff_blocks.get(index))
            .map(|block| {
                if window.modifiers().control
                    && block.kind() == rustgit_client::diff::RowKind::Changed
                {
                    "Append"
                } else {
                    if self.diff_side == Some(1) {
                        "Accept    Ctrl+Alt+A"
                    } else {
                        "Accept    Ctrl+Alt+R"
                    }
                }
            });
        let editor = div()
            .id("editor")
            .size_full()
            .when(self.is_file, |view| view.font_family(FILE_FONT))
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                if !event.modifiers.shift || this.scroll.max_offset().width <= px(0.) {
                    return;
                }
                let delta = event.delta.pixel_delta(this.line_height());
                if delta.x == px(0.) && delta.y != px(0.) {
                    let mut offset = this.scroll.offset();
                    offset.x = (offset.x + delta.y).clamp(-this.scroll.max_offset().width, px(0.));
                    this.scroll.set_offset(offset);
                    window.refresh();
                    cx.stop_propagation();
                }
            }))
            .key_context("Editor")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::document_start))
            .on_action(cx.listener(Self::document_end))
            .on_action(cx.listener(Self::select_document_start))
            .on_action(cx.listener(Self::select_document_end))
            .on_action(cx.listener(Self::next_word))
            .on_action(cx.listener(Self::previous_word))
            .on_action(cx.listener(Self::select_next_word))
            .on_action(cx.listener(Self::select_previous_word))
            .on_action(cx.listener(Self::delete_next_word))
            .on_action(cx.listener(Self::delete_previous_word))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::unindent))
            .on_modifiers_changed(cx.listener(|_, _, _, cx| cx.notify()))
            .when_some(diff_hint, |view, title| {
                view.tooltip(move |_, cx| cx.new(|_| crate::ui::Hint(title.into())).into())
            })
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered && this.fold_hover.take().is_some() {
                    cx.notify();
                }
                if !*hovered && this.diff_hover.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.break_undo_group();
                    if let Some(group) = this.fold_at_point(event.position) {
                        cx.emit(FoldRequested { group, row: None });
                        cx.stop_propagation();
                        return;
                    }
                    if let Some(index) = this.diff_action_at(event.position) {
                        let append = event.modifiers.control
                            && this.diff_blocks[index].kind()
                                == rustgit_client::diff::RowKind::Changed;
                        cx.emit(DiffAction {
                            index,
                            append,
                            window: window.window_handle(),
                        });
                        cx.stop_propagation();
                        return;
                    }
                    window.focus(&this.focus);
                    this.selecting = true;
                    this.word_anchor = None;
                    let in_gutter = this.line_numbers
                        && this
                            .viewport
                            .is_some_and(|area| this.gutter_bounds(area).contains(&event.position));
                    if in_gutter || event.click_count >= 3 && !event.modifiers.shift {
                        let row = this.point_row(event.position);
                        let anchor = if event.modifiers.shift {
                            this.row_for_offset(this.anchor)
                        } else {
                            row
                        };
                        this.line_anchor = Some(anchor);
                        this.select_lines(anchor, row, cx);
                        if !in_gutter {
                            this.caret = this.point_index(event.position);
                        }
                    } else {
                        this.line_anchor = None;
                        if event.click_count == 2 && !event.modifiers.shift {
                            let word = this.word_at_point(event.position);
                            this.anchor = word.start;
                            this.move_to(word.end, true, cx);
                            this.word_anchor = Some(word);
                        } else {
                            this.move_to(
                                this.point_index(event.position),
                                event.modifiers.shift,
                                cx,
                            );
                        }
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let fold = this.fold_at_point(event.position);
                if this.fold_hover != fold {
                    this.fold_hover = fold;
                    cx.notify();
                }
                let hover = this.diff_action_at(event.position);
                if this.diff_hover != hover {
                    this.diff_hover = hover;
                    cx.notify();
                }
                if this.selecting {
                    if let Some(anchor) = this.line_anchor {
                        this.select_lines(anchor, this.point_row(event.position), cx);
                    } else if let Some(anchor) = &this.word_anchor {
                        let word = this.word_at_point(event.position);
                        let left = word.start < anchor.start;
                        this.anchor = if left { anchor.end } else { anchor.start };
                        this.move_to(if left { word.start } else { word.end }, true, cx);
                    } else {
                        this.move_to(this.point_index(event.position), true, cx);
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if this.diff_side.is_none()
                        || this.viewport.is_some_and(|viewport| {
                            this.gutter_bounds(viewport).contains(&event.position)
                        })
                    {
                        return;
                    }
                    window.focus(&this.focus);
                    let index = this.point_index(event.position);
                    if this.fold_at_point(event.position).is_none()
                        && (this.selection.is_empty()
                            || index < this.selection.start
                            || index > this.selection.end)
                    {
                        this.move_to(index, false, cx);
                    }
                    cx.emit(DiffContextRequested {
                        position: event.position,
                        window: window.window_handle(),
                    });
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.selecting = false;
                    this.line_anchor = None;
                    this.word_anchor = None;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.selecting = false;
                    this.line_anchor = None;
                    this.word_anchor = None;
                }),
            )
            .child(EditorElement(cx.entity()));
        let content = if let Some(scrollbars) = &self.scrollbars {
            div()
                .relative()
                .size_full()
                .child(editor)
                .child(scrollbars.pixels(self.scroll.clone(), true, &self.diff_stripes))
                .into_any_element()
        } else {
            editor.into_any_element()
        };
        self.file_find_view(content, window, cx)
    }
}
