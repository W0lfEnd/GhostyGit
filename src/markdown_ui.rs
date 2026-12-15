use super::*;
use crate::scrollbar::Scrollbars;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use rustgit_client::cancellation::Cancellation;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Component, Path},
    rc::Rc,
};

const PREVIEW_LIMIT: usize = 1024 * 1024;
const BLOCK_LIMIT: usize = 20_000;
const IMAGE_BYTES: usize = 12 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Source,
    Split,
    Preview,
}

pub(super) fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
}

pub(super) struct State {
    target: Option<(u64, u64)>,
    task: Option<Task<()>>,
    cancellation: Option<Cancellation>,
    blocks: Arc<Vec<Block>>,
    list: ListState,
    scrollbars: Scrollbars,
    width: f32,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    destination: Option<(PathBuf, String)>,
    images: Images,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            target: None,
            task: None,
            cancellation: None,
            blocks: Arc::default(),
            list: ListState::new(0, ListAlignment::Top, px(240.)),
            scrollbars: Scrollbars::default(),
            width: 0.5,
            bounds: Rc::new(Cell::new(None)),
            destination: None,
            images: Images::default(),
        }
    }

    fn cancel_parse(&mut self) {
        if let Some(cancellation) = self.cancellation.take() {
            cancellation.cancel();
        }
        self.task.take();
    }

    pub(super) fn release_images(&mut self, cx: &mut App) {
        self.images.request.take();
        self.images.bytes = 0;
        let pictures = std::mem::take(&mut self.images.data)
            .borrow_mut()
            .drain()
            .filter_map(|(_, value)| value)
            .collect::<Vec<_>>();
        retire_images(pictures, cx);
        if let Some(watcher) = &self.images.watcher {
            watcher.set(std::iter::empty());
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.cancel_parse();
    }
}

type ImageData = Rc<RefCell<HashMap<PathBuf, Option<Arc<RenderImage>>>>>;

#[derive(Default)]
struct Images {
    data: ImageData,
    request: Option<(PathBuf, Task<()>)>,
    watcher: Option<watch::Files>,
    bytes: usize,
}

impl Images {
    fn sync_watch(&self, root: &Path) {
        if let Some(watcher) = &self.watcher {
            watcher.set(
                self.data
                    .borrow()
                    .keys()
                    .chain(self.request.iter().map(|(path, _)| path))
                    .map(|path| root.join(path)),
            );
        }
    }

    fn remove(&mut self, matches: impl Fn(&Path) -> bool, cx: &mut App) -> bool {
        let mut changed = self.request.as_ref().is_some_and(|(path, _)| matches(path));
        if changed {
            self.request.take();
        }
        let mut retired = Vec::new();
        self.data.borrow_mut().retain(|path, image| {
            if !matches(path) {
                return true;
            }
            changed = true;
            if let Some(image) = image.take() {
                self.bytes -= image.as_bytes(0).map_or(0, <[u8]>::len);
                retired.push(image);
            }
            false
        });
        retire_images(retired, cx);
        changed
    }
}

fn retire_images(images: Vec<Arc<RenderImage>>, cx: &mut App) {
    if !images.is_empty() {
        cx.defer(move |cx| {
            for image in images {
                cx.drop_image(image, None);
            }
        });
    }
}

struct Picture {
    at: usize,
    href: String,
    alt: String,
    link: Option<SharedString>,
}

struct ImageLabel {
    picture: Picture,
    depth: usize,
}

#[derive(Default)]
struct Inline {
    text: String,
    styles: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, SharedString)>,
    pictures: Vec<Picture>,
}

enum Block {
    Text {
        inline: Inline,
        heading: u8,
        anchor: Option<Heading>,
        depth: usize,
        quote: bool,
    },
    Code(String),
    Table {
        cells: Vec<Inline>,
        header: bool,
    },
    Rule,
    Notice(&'static str),
}

struct Heading {
    id: String,
    offset: usize,
}

#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    inline: Inline,
    heading: u8,
    heading_id: Option<String>,
    heading_offset: usize,
    anchors: HashMap<String, usize>,
    quote: usize,
    lists: Vec<Option<u64>>,
    code: bool,
    table: Option<(Vec<Inline>, bool)>,
    bold: usize,
    italic: usize,
    strike: usize,
    links: Vec<SharedString>,
    image: Option<ImageLabel>,
}

impl Reader {
    fn push_text(&mut self, text: &str, code: bool) {
        let start = self.inline.text.len();
        self.inline.text.push_str(text);
        let range = start..self.inline.text.len();
        if range.is_empty() {
            return;
        }
        if self.bold > 0 || self.italic > 0 || self.strike > 0 || code || !self.links.is_empty() {
            self.inline.styles.push((
                range.clone(),
                HighlightStyle {
                    font_weight: (self.bold > 0).then_some(FontWeight::SEMIBOLD),
                    font_style: (self.italic > 0).then_some(FontStyle::Italic),
                    background_color: code.then(|| rgb(CHROME).into()),
                    color: (!self.links.is_empty()).then(|| rgb(BLUE).into()),
                    strikethrough: (self.strike > 0).then_some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                    ..Default::default()
                },
            ));
        }
        if let Some(link) = self.links.last() {
            self.inline.links.push((range, link.clone()));
        }
    }

    fn flush(&mut self) {
        if self.inline.text.is_empty() && self.inline.pictures.is_empty() {
            return;
        }
        let inline = std::mem::take(&mut self.inline);
        if self.code {
            self.blocks.push(Block::Code(inline.text));
        } else {
            let anchor = (self.heading > 0).then(|| {
                let base = self
                    .heading_id
                    .take()
                    .unwrap_or_else(|| heading_anchor(&inline.text));
                let mut next = *self.anchors.get(&base).unwrap_or(&0);
                let mut anchor = base.clone();
                while self.anchors.contains_key(&anchor) {
                    next += 1;
                    anchor = format!("{base}-{next}");
                }
                self.anchors.insert(base, next);
                self.anchors.entry(anchor.clone()).or_default();
                Heading {
                    id: anchor,
                    offset: self.heading_offset,
                }
            });
            self.blocks.push(Block::Text {
                inline,
                heading: self.heading,
                anchor,
                depth: self.lists.len().min(12),
                quote: self.quote > 0,
            });
        }
    }

    fn event(&mut self, event: Event<'_>, offset: usize) {
        if let Some(image) = &mut self.image {
            match event {
                Event::Start(Tag::Image { .. }) => image.depth += 1,
                Event::End(TagEnd::Image) if image.depth == 0 => {
                    let label = self.image.take().unwrap();
                    self.inline.pictures.push(label.picture);
                }
                Event::End(TagEnd::Image) => image.depth -= 1,
                Event::Text(text) | Event::Code(text) => image.picture.alt.push_str(&text),
                Event::SoftBreak | Event::HardBreak => image.picture.alt.push(' '),
                _ => {}
            }
            return;
        }
        match event {
            Event::Start(Tag::Heading { level, id, .. }) => {
                self.flush();
                self.heading = level as u8;
                self.heading_id = id.map(|id| id.into_string());
                self.heading_offset = offset;
            }
            Event::End(TagEnd::Heading(_)) => {
                self.flush();
                self.heading = 0;
            }
            Event::End(TagEnd::Paragraph | TagEnd::Item | TagEnd::HtmlBlock) => self.flush(),
            Event::Start(Tag::CodeBlock(_)) => {
                self.flush();
                self.code = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                self.flush();
                self.code = false;
            }
            Event::Start(Tag::BlockQuote(_)) => {
                self.flush();
                self.quote += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                self.flush();
                self.quote -= 1;
            }
            Event::Start(Tag::List(first)) => {
                self.flush();
                self.lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                self.flush();
                self.lists.pop();
            }
            Event::Start(Tag::Item) => {
                self.flush();
                if let Some(Some(number)) = self.lists.last_mut() {
                    self.inline.text.push_str(&format!("{number}.  "));
                    *number = number.saturating_add(1);
                } else {
                    self.inline.text.push_str("•  ");
                }
            }
            Event::TaskListMarker(checked) => {
                if self.inline.text == "•  " {
                    self.inline.text.clear();
                }
                self.push_text(if checked { "☑  " } else { "☐  " }, false);
            }
            Event::Start(Tag::TableHead) => self.table = Some((Vec::new(), true)),
            Event::Start(Tag::TableRow) => self.table = Some((Vec::new(), false)),
            Event::End(TagEnd::TableCell) => {
                if let Some((cells, _)) = &mut self.table {
                    cells.push(std::mem::take(&mut self.inline));
                }
            }
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                if let Some((cells, header)) = self.table.take() {
                    self.blocks.push(Block::Table { cells, header });
                }
            }
            Event::Start(Tag::Strong) => self.bold += 1,
            Event::End(TagEnd::Strong) => self.bold -= 1,
            Event::Start(Tag::Emphasis) => self.italic += 1,
            Event::End(TagEnd::Emphasis) => self.italic -= 1,
            Event::Start(Tag::Strikethrough) => self.strike += 1,
            Event::End(TagEnd::Strikethrough) => self.strike -= 1,
            Event::Start(Tag::Link { dest_url, .. }) => {
                self.links.push(SharedString::from(dest_url.into_string()))
            }
            Event::End(TagEnd::Link) => {
                self.links.pop();
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                self.image = Some(ImageLabel {
                    picture: Picture {
                        at: self.inline.text.len(),
                        href: dest_url.into_string(),
                        alt: String::new(),
                        link: self.links.last().cloned(),
                    },
                    depth: 0,
                });
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                self.push_text(&text, false)
            }
            Event::Code(text) => self.push_text(&text, true),
            Event::SoftBreak => self.push_text(" ", false),
            Event::HardBreak => self.push_text("\n", false),
            Event::Rule => {
                self.flush();
                self.blocks.push(Block::Rule);
            }
            _ => {}
        }
    }
}

fn parse(source: &str) -> Vec<Block> {
    let cancellation = Cancellation::current();
    if cancellation
        .as_ref()
        .is_some_and(Cancellation::is_cancelled)
    {
        return Vec::new();
    }
    if source.len() > PREVIEW_LIMIT {
        return vec![Block::Notice(
            "Markdown preview supports files up to 1 MiB.",
        )];
    }
    let mut reader = Reader::default();
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_HEADING_ATTRIBUTES;
    for (index, (event, range)) in Parser::new_ext(source, options)
        .into_offset_iter()
        .enumerate()
    {
        if index % 256 == 0
            && cancellation
                .as_ref()
                .is_some_and(Cancellation::is_cancelled)
        {
            return Vec::new();
        }
        reader.event(event, range.start);
        if reader.blocks.len() >= BLOCK_LIMIT
            || index >= 80_000
            || reader.inline.text.len() > 64 * 1024
            || reader.inline.pictures.len() >= 64
        {
            reader.blocks.push(Block::Notice(
                "The Markdown preview reached its block limit.",
            ));
            return reader.blocks;
        }
    }
    reader.flush();
    reader.blocks
}

impl Client {
    pub(super) fn prepare_markdown(&mut self, cx: &mut Context<Self>) {
        let active = self.active_markdown().filter(|(_, mode, _, path)| {
            *mode != Mode::Source
                || self
                    .editors
                    .markdown
                    .destination
                    .as_ref()
                    .is_some_and(|(file, _)| file == path)
        });
        let Some((id, _, editor, path)) = active else {
            if self.editors.markdown.target.is_some() {
                let state = &mut self.editors.markdown;
                state.cancel_parse();
                state.target = None;
                state.blocks = Arc::default();
                state.list.reset(0);
                state.scrollbars.clear_drag();
                state.release_images(cx);
            }
            return;
        };
        let target = (id, editor.read(cx).revision());
        let state = &mut self.editors.markdown;
        if state.target == Some(target) {
            if state.task.is_none() {
                self.complete_markdown_destination(cx);
            }
            return;
        }
        if state.target.is_none_or(|(previous, _)| previous != id) {
            state.blocks = Arc::default();
            state.list.reset(0);
            state.scrollbars.clear_drag();
            state.release_images(cx);
        }
        state.cancel_parse();
        state.target = Some(target);
        let source = editor.read(cx).snapshot();
        let executor = cx.background_executor().clone();
        let cancellation = Cancellation::new();
        state.cancellation = Some(cancellation.clone());
        state.task = Some(cx.spawn(async move |owner, cx| {
            executor.timer(Duration::from_millis(120)).await;
            let blocks = executor
                .spawn(async move { cancellation.run(|| parse(&source)) })
                .await;
            let _ = owner.update(cx, |this, cx| {
                if !this.active_markdown().is_some_and(|(id, _, editor, file)| {
                    id == target.0 && editor.read(cx).revision() == target.1 && file == path
                }) {
                    return;
                }
                let state = &mut this.editors.markdown;
                if state.target != Some(target) {
                    return;
                }
                let offset = state.list.logical_scroll_top();
                state.list.reset(blocks.len());
                state.scrollbars.clear_drag();
                if offset.item_ix < blocks.len() {
                    state.list.scroll_to(offset);
                }
                state.blocks = Arc::new(blocks);
                state.task = None;
                state.cancellation = None;
                if this.watch_diagnostics {
                    rustgit_client::diagnostic!(
                        "MARKDOWN rendered tab={} revision={} blocks={}",
                        target.0,
                        target.1,
                        state.blocks.len()
                    );
                }
                this.retain_markdown_images(&path, cx);
                this.complete_markdown_destination(cx);
                cx.notify();
            });
        }));
    }

    pub(super) fn markdown_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some((id, mode, _, _)) = self.active_markdown() else {
            return div().into_any_element();
        };
        div()
            .flex_shrink_0()
            .flex()
            .gap(px(2.))
            .px(px(4.))
            .children(
                [
                    (Mode::Source, "file", "Show Markdown Editor"),
                    (
                        Mode::Split,
                        "markdown-split",
                        "Show Markdown Editor and Preview",
                    ),
                    (Mode::Preview, "eye", "Show Markdown Preview"),
                ]
                .into_iter()
                .map(|(next, image, label)| {
                    tool(image, label)
                        .size(px(24.))
                        .when(mode == next, |d| d.bg(rgb(0x393b40)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.set_markdown_mode(id, next, window, cx);
                        }))
                }),
            )
            .into_any_element()
    }

    pub(super) fn file_editor_area(
        &self,
        editor: Entity<Editor>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.active_markdown();
        let mode = active
            .as_ref()
            .map_or(Mode::Source, |(_, mode, _, _)| *mode);
        let state = &self.editors.markdown;
        let source = || {
            let mut pane = div()
                .flex_1()
                .w_0()
                .min_w_0()
                .min_h_0()
                .child(editor.clone());
            if mode == Mode::Split {
                pane.style().flex_grow = Some(state.width);
            }
            pane
        };
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .relative()
            .when(mode != Mode::Preview, |d| d.child(source()))
            .when(mode == Mode::Split, |d| {
                let bounds = state.bounds.clone();
                d.child(
                    canvas(move |area, _, _| bounds.set(Some(area)), |_, _, _, _| {})
                        .absolute()
                        .inset_0(),
                )
                .child(
                    div()
                        .id("markdown-splitter")
                        .w(px(6.))
                        .h_full()
                        .flex_shrink_0()
                        .cursor_col_resize()
                        .flex()
                        .justify_center()
                        .hover(|d| d.bg(rgb(CHROME)))
                        .child(div().w(px(1.)).h_full().bg(rgb(0x393b40)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                if event.click_count == 2 {
                                    this.editors.markdown.width = 0.5;
                                    this.split = None;
                                    cx.notify();
                                } else if let Some(bounds) = this.editors.markdown.bounds.get() {
                                    this.split = Some(Split::Markdown(bounds));
                                }
                            }),
                        ),
                )
            })
            .when(mode != Mode::Source, |d| {
                let state = &self.editors.markdown;
                let blocks = state.blocks.clone();
                let document = active.as_ref().map(|(tab, _, _, file)| PreviewDocument {
                    tab: *tab,
                    file: Arc::new(file.clone()),
                    owner: cx.weak_entity(),
                    pictures: state.images.data.clone(),
                });
                let mut pane = div()
                    .flex_1()
                    .w_0()
                    .min_w_0()
                    .min_h_0()
                    .relative()
                    .bg(rgb(PANEL))
                    .when(blocks.is_empty() && state.task.is_some(), |d| {
                        d.child(
                            div()
                                .p(px(24.))
                                .text_color(rgb(MUTED))
                                .child("Loading Markdown preview…"),
                        )
                    })
                    .child(
                        list(state.list.clone(), move |index, _, cx| {
                            blocks.get(index).map_or_else(
                                || div().into_any_element(),
                                |block| render_block(block, index, document.as_ref(), cx),
                            )
                        })
                        .size_full(),
                    )
                    .child(state.scrollbars.markdown(state.list.clone()));
                if mode == Mode::Split {
                    pane.style().flex_grow = Some(1. - state.width);
                }
                d.child(pane)
            })
            .into_any_element()
    }

    pub(super) fn resize_markdown(&mut self, bounds: Bounds<Pixels>, x: Pixels) {
        let width = f32::from(bounds.size.width);
        if width > 0. {
            let minimum = (140. / width).min(0.5);
            self.editors.markdown.width =
                (f32::from(x - bounds.left()) / width).clamp(minimum, 1. - minimum);
        }
    }

    pub(super) fn log_markdown_width(&self) {
        rustgit_client::diagnostic!("MARKDOWN splitter_ratio={:.3}", self.editors.markdown.width);
    }

    fn reveal_markdown_anchor(&mut self, anchor: &str, cx: &mut Context<Self>) {
        let Some(anchor) = decode_url_part(anchor) else {
            return;
        };
        let state = &self.editors.markdown;
        if let Some((index, _)) = find_heading(&state.blocks, &anchor) {
            state.list.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
            if self.watch_diagnostics {
                rustgit_client::diagnostic!("MARKDOWN anchor={anchor} block={index}");
            }
            cx.notify();
        }
    }

    pub(super) fn cancel_markdown_destination(&mut self) {
        self.editors.markdown.destination = None;
    }

    fn complete_markdown_destination(&mut self, cx: &mut Context<Self>) {
        let Some((id, mode, editor, file)) = self.active_markdown() else {
            return;
        };
        let state = &mut self.editors.markdown;
        if !state
            .destination
            .as_ref()
            .is_some_and(|(path, _)| *path == file)
        {
            return;
        }
        let (_, anchor) = state.destination.take().unwrap();
        if let Some((index, offset)) = find_heading(&state.blocks, &anchor) {
            editor.update(cx, |editor, cx| editor.caret_to_offset(offset, cx));
            if mode != Mode::Source {
                state.list.scroll_to(ListOffset {
                    item_ix: index,
                    offset_in_item: px(0.),
                });
            }
            if self.watch_diagnostics {
                rustgit_client::diagnostic!(
                    "MARKDOWN linked_heading tab={id} anchor={anchor} offset={offset}"
                );
            }
        } else {
            self.status = format!("Heading “{anchor}” was not found in {}.", file.display());
        }
        cx.notify();
    }

    fn open_markdown_link(&mut self, file: &Path, target: &str, cx: &mut Context<Self>) {
        if let Some(anchor) = target.strip_prefix('#') {
            self.reveal_markdown_anchor(anchor, cx);
            return;
        }
        let Some(path) = relative_link(file, target) else {
            return;
        };
        let before = self.epoch;
        self.request(Request::ProjectFile(path.clone()), cx);
        if (self.epoch != before || self.nav.preview_path.as_ref() == Some(&path))
            && is_markdown(&path)
            && let Some((_, anchor)) = target.split_once('#')
            && !anchor.is_empty()
            && let Some(anchor) = decode_url_part(anchor)
        {
            self.editors.markdown.destination = Some((path, anchor));
            cx.notify();
        }
    }

    fn load_markdown_image(
        &mut self,
        tab: u64,
        data: ImageData,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let state = &mut self.editors.markdown;
        if !Rc::ptr_eq(&state.images.data, &data)
            || state.target.is_none_or(|(id, _)| id != tab)
            || state.images.request.is_some()
            || state.images.data.borrow().contains_key(&path)
            || state.images.data.borrow().len() >= watch::MARKDOWN_IMAGE_PATH_LIMIT
        {
            return;
        }
        let root = repo.root.clone();
        let read_path = path.clone();
        let task = cx
            .background_executor()
            .spawn(async move { crate::markdown_image::load(&repo, &read_path) });
        state.images.request = Some((
            path.clone(),
            cx.spawn(async move |owner, cx| {
                let picture = task.await;
                let _ = owner.update(cx, |this, cx| {
                    let state = &mut this.editors.markdown;
                    if !Rc::ptr_eq(&state.images.data, &data)
                        || state.target.is_none_or(|(id, _)| id != tab)
                        || state
                            .images
                            .request
                            .as_ref()
                            .is_none_or(|(pending, _)| *pending != path)
                    {
                        return;
                    }
                    state.images.request.take();
                    let picture = picture.filter(|image| {
                        let bytes = image.as_bytes(0).map_or(0, <[u8]>::len);
                        if state.images.bytes + bytes <= IMAGE_BYTES {
                            state.images.bytes += bytes;
                            true
                        } else {
                            false
                        }
                    });
                    if this.watch_diagnostics {
                        rustgit_client::diagnostic!(
                            "MARKDOWN image tab={tab} path={path:?} loaded={}",
                            picture.is_some()
                        );
                    }
                    state.images.data.borrow_mut().insert(path, picture);
                    cx.notify();
                });
            }),
        ));
        // Keep the pending path in the shared monitor before the read finishes.
        state.images.sync_watch(&root);
    }

    fn retain_markdown_images(&mut self, document: &Path, cx: &mut Context<Self>) {
        let state = &mut self.editors.markdown;
        if state.images.data.borrow().is_empty() && state.images.request.is_none() {
            return;
        }
        let used: HashSet<_> = state
            .blocks
            .iter()
            .flat_map(|block| match block {
                Block::Text { inline, .. } => std::slice::from_ref(inline),
                Block::Table { cells, .. } => cells.as_slice(),
                _ => &[],
            })
            .flat_map(|inline| &inline.pictures)
            .filter_map(|picture| relative_link(document, &picture.href))
            .collect();
        if state.images.remove(|path| !used.contains(path), cx)
            && let Some(repo) = &self.repo
        {
            state.images.sync_watch(&repo.root);
        }
    }

    pub(super) fn set_markdown_image_watcher(&mut self, watcher: Option<watch::Files>) {
        let images = &mut self.editors.markdown.images;
        images.watcher = watcher;
        if let Some(repo) = &self.repo {
            images.sync_watch(&repo.root);
        }
    }

    pub(super) fn invalidate_markdown_images(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let Some(repo) = &self.repo else {
            return;
        };
        if self.editors.markdown.images.remove(
            |path| {
                let absolute = repo.root.join(path);
                paths
                    .iter()
                    .any(|changed| rustgit_client::navigation::same_path(changed, &absolute))
            },
            cx,
        ) {
            self.editors.markdown.images.sync_watch(&repo.root);
            cx.notify();
        }
    }
}

#[derive(Clone)]
struct PreviewDocument {
    tab: u64,
    file: Arc<PathBuf>,
    owner: WeakEntity<Client>,
    pictures: ImageData,
}

fn find_heading(blocks: &[Block], id: &str) -> Option<(usize, usize)> {
    blocks.iter().enumerate().find_map(|(index, block)| {
        if let Block::Text {
            anchor: Some(heading),
            ..
        } = block
            && heading.id == id
        {
            Some((index, heading.offset))
        } else {
            None
        }
    })
}

fn render_block(
    block: &Block,
    index: usize,
    document: Option<&PreviewDocument>,
    cx: &mut App,
) -> AnyElement {
    let row = div()
        .id(("markdown-block", index))
        .px(px(24.))
        .text_color(rgb(0xd1d3d9));
    match block {
        Block::Text {
            inline,
            heading,
            anchor: _,
            depth,
            quote,
        } => {
            let size = match heading {
                1 => 28.,
                2 => 23.,
                3 => 19.,
                4 => 16.,
                _ => 14.,
            };
            row.pl(px(24.
                + *depth as f32 * 18.
                + if *quote { 12. } else { 0. }))
                .pt(px(if *heading > 0 { 14. } else { 4. }))
                .pb(px(if *depth > 0 { 3. } else { 8. }))
                .text_size(px(size))
                .line_height(px(size * 1.45))
                .when(*heading > 0, |d| d.font_weight(FontWeight::SEMIBOLD))
                .when(*quote, |d| {
                    d.text_color(rgb(MUTED))
                        .border_l_2()
                        .border_color(rgb(BORDER))
                })
                .child(render_inline(inline, 0, document, cx))
                .into_any_element()
        }
        Block::Code(code) => row
            .py(px(8.))
            .child(
                div()
                    .rounded(px(4.))
                    .bg(rgb(CHROME))
                    .p(px(10.))
                    .font_family("JetBrains Mono")
                    .whitespace_normal()
                    .child(code.trim_end_matches('\n').to_owned()),
            )
            .into_any_element(),
        Block::Table { cells, header } => row
            .w_full()
            .flex()
            .children(cells.iter().enumerate().map(|(column, cell)| {
                div()
                    .flex_1()
                    .w_0()
                    .min_w_0()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .p(px(6.))
                    .when(*header, |d| {
                        d.bg(rgb(CHROME)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(render_inline(cell, column, document, cx))
            }))
            .into_any_element(),
        Block::Rule => row
            .py(px(12.))
            .child(div().h(px(1.)).bg(rgb(0x393b40)))
            .into_any_element(),
        Block::Notice(message) => row
            .py(px(12.))
            .text_color(rgb(MUTED))
            .child(*message)
            .into_any_element(),
    }
}

fn render_inline(
    inline: &Inline,
    cell: usize,
    document: Option<&PreviewDocument>,
    cx: &mut App,
) -> AnyElement {
    if inline.pictures.is_empty() {
        return render_text(inline, 0..inline.text.len(), cell, 0, document);
    }
    let mut view = div().flex().flex_col().gap(px(3.));
    let mut start = 0;
    for (index, picture) in inline.pictures.iter().enumerate() {
        if start < picture.at {
            view = view.child(render_text(
                inline,
                start..picture.at,
                cell,
                index,
                document,
            ));
        }
        view = view.child(render_picture(picture, cell, index, document, cx));
        start = picture.at;
    }
    if start < inline.text.len() {
        view = view.child(render_text(
            inline,
            start..inline.text.len(),
            cell,
            inline.pictures.len(),
            document,
        ));
    }
    view.into_any_element()
}

fn render_text(
    inline: &Inline,
    section: Range<usize>,
    cell: usize,
    part: usize,
    document: Option<&PreviewDocument>,
) -> AnyElement {
    let adjust = |range: &Range<usize>| {
        let start = range.start.max(section.start);
        let end = range.end.min(section.end);
        (start < end).then(|| start - section.start..end - section.start)
    };
    let text = StyledText::new(inline.text[section.clone()].to_owned()).with_highlights(
        inline
            .styles
            .iter()
            .filter_map(|(range, style)| adjust(range).map(|range| (range, *style))),
    );
    let (ranges, targets): (Vec<_>, Vec<_>) = inline
        .links
        .iter()
        .filter_map(|(range, url)| adjust(range).map(|range| (range, url.clone())))
        .unzip();
    if ranges.is_empty() {
        return text.into_any_element();
    }
    let document = document.cloned();
    InteractiveText::new(
        SharedString::from(format!("markdown-link-{cell}-{part}")),
        text,
    )
    .on_click(ranges, move |index, _, cx| {
        open_preview_link(document.as_ref(), targets[index].as_ref(), cx);
    })
    .into_any_element()
}

fn render_picture(
    picture: &Picture,
    cell: usize,
    index: usize,
    document: Option<&PreviewDocument>,
    cx: &mut App,
) -> AnyElement {
    let data = document.and_then(|document| {
        let path = relative_link(&document.file, &picture.href)?;
        let pictures = document.pictures.borrow();
        if let Some(image) = pictures.get(&path) {
            return image.clone();
        }
        if pictures.len() < watch::MARKDOWN_IMAGE_PATH_LIMIT {
            let owner = document.owner.clone();
            let tab = document.tab;
            let data = document.pictures.clone();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |this, cx| this.load_markdown_image(tab, data, path, cx));
            });
        }
        None
    });
    let mut view = div()
        .id(SharedString::from(format!("markdown-image-{cell}-{index}")))
        .max_w_full();
    if let Some(image) = data {
        let size = image.size(0);
        view = view.relative().w(px(size.width.0 as f32)).child(
            img(image)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain),
        );
        view.style().aspect_ratio = Some(size.width.0 as f32 / size.height.0 as f32);
    } else {
        view = view
            .flex()
            .items_center()
            .gap(px(5.))
            .text_color(rgb(MUTED))
            .child(icon("file-image").size(px(14.)))
            .child(if picture.alt.is_empty() {
                "Image unavailable".into()
            } else {
                picture.alt.clone()
            });
    }
    if let Some(link) = picture.link.clone() {
        let document = document.cloned();
        view = view.cursor_pointer().on_click(move |_, _, cx| {
            open_preview_link(document.as_ref(), &link, cx);
        });
    }
    view.into_any_element()
}

fn open_preview_link(document: Option<&PreviewDocument>, target: &str, cx: &mut App) {
    if target.starts_with("https://") || target.starts_with("http://") {
        cx.open_url(target);
    } else if let Some(document) = document {
        let _ = document.owner.update(cx, |this, cx| {
            this.open_markdown_link(&document.file, target, cx)
        });
    }
}

fn heading_anchor(text: &str) -> String {
    text.trim()
        .chars()
        .flat_map(char::to_lowercase)
        .filter_map(|ch| {
            if ch.is_whitespace() {
                Some('-')
            } else {
                (ch.is_alphanumeric() || matches!(ch, '-' | '_')).then_some(ch)
            }
        })
        .collect()
}

fn decode_url_part(value: &str) -> Option<String> {
    let mut input = value.as_bytes().iter().copied();
    let mut bytes = Vec::with_capacity(value.len());
    while let Some(byte) = input.next() {
        bytes.push(if byte == b'%' {
            let high = char::from(input.next()?).to_digit(16)?;
            let low = char::from(input.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            byte
        });
    }
    String::from_utf8(bytes).ok()
}

fn relative_link(file: &Path, target: &str) -> Option<PathBuf> {
    let encoded = target.split(['#', '?']).next()?;
    let target = decode_url_part(encoded)?;
    if target.is_empty() || target.contains([':', '\\', '\0']) || target.starts_with("//") {
        return None;
    }
    let (mut path, target) = if let Some(target) = target.strip_prefix('/') {
        (PathBuf::new(), target)
    } else {
        (file.parent()?.to_path_buf(), target.as_str())
    };
    for component in Path::new(target).components() {
        match component {
            Component::Normal(name) => path.push(name),
            Component::CurDir => {}
            Component::ParentDir if path.pop() => {}
            _ => return None,
        }
    }
    (!path.as_os_str().is_empty()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn preview_assigns_unique_heading_ids_and_decodes_link_fragments() {
        let blocks = parse("## One & **two**\n\n## One & **two**\n\n## Вступ {#вступ-1}");
        let ids = blocks
            .iter()
            .filter_map(|block| {
                if let Block::Text {
                    anchor: Some(anchor),
                    ..
                } = block
                {
                    Some(anchor.id.as_str())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(ids, ["one--two", "one--two-1", "вступ-1"]);
        assert_eq!(
            decode_url_part("%D0%92%D1%81%D1%82%D1%83%D0%BF-1").as_deref(),
            Some("Вступ-1")
        );
        assert!(decode_url_part("bad%g1").is_none());
        assert_eq!(find_heading(&blocks, "one--two-1"), Some((1, 18)));
    }

    #[test]
    fn preview_preserves_images_alt_text_and_normalizes_project_links() {
        let blocks = parse(
            "[![Preview **color**](../img/light%20mode.png)](guide.md#install)\n\n| Image |\n|---|\n| ![](local.svg) |",
        );
        let Block::Text { inline, .. } = &blocks[0] else {
            panic!("expected an image in a paragraph")
        };
        assert!(inline.text.is_empty());
        assert_eq!(inline.pictures[0].alt, "Preview color");
        assert_eq!(
            inline.pictures[0].link.as_ref().map(AsRef::as_ref),
            Some("guide.md#install")
        );
        assert!(
            matches!(&blocks[2], Block::Table { cells, .. } if cells[0].pictures[0].href == "local.svg")
        );
        let source = Path::new("docs/README.md");
        assert_eq!(
            relative_link(source, &inline.pictures[0].href),
            Some(PathBuf::from("img").join("light mode.png"))
        );
        assert_eq!(
            relative_link(source, "/work/Guide%20Notes.md?view=1#intro"),
            Some(PathBuf::from("work").join("Guide Notes.md"))
        );
        for invalid in [
            "//server/image.svg",
            "%5cserver",
            "C%3A/file",
            "https://example.test/img.png",
            "../%2e%2e/private",
        ] {
            assert_eq!(relative_link(source, invalid), None);
        }
    }

    #[test]
    fn preview_preserves_tables_tasks_and_relative_links() {
        let blocks = parse(
            "## Заголовок\n\n| Назва | Опис |\n|---|---|\n| [Док](docs/guide.md) | `code` |\n\n- [x] Готово",
        );
        let [
            Block::Text { heading: 2, .. },
            Block::Table {
                cells: head,
                header: true,
            },
            Block::Table {
                cells,
                header: false,
            },
            Block::Text { inline, .. },
        ] = &blocks[..]
        else {
            panic!("unexpected Markdown block order")
        };
        assert_eq!(head.len(), 2);
        assert_eq!(cells[0].text, "Док");
        assert_eq!(cells[0].links[0].1.as_ref(), "docs/guide.md");
        assert_eq!(cells[1].text, "code");
        assert!(inline.text.starts_with("☑"));
        assert_eq!(
            relative_link(Path::new("docs/a.md"), "../README.md"),
            Some("README.md".into())
        );
        assert_eq!(
            relative_link(Path::new("docs/a.md"), "../../outside.md"),
            None
        );
    }
}
