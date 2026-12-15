use super::*;
use rustgit_client::{cancellation::Cancellation, diff::OneSided, git::Change, image_diff::Source};
use std::{path::Path, time::Duration};

pub(super) use rustgit_client::image_diff::supports;

#[derive(Clone)]
pub(crate) enum Target {
    Project(PathBuf),
    Working(Change),
    Revision(Source),
    Diff([Option<Source>; 2]),
}

impl Target {
    fn pane_count(&self) -> usize {
        match self {
            Self::Diff([Some(_), Some(_)]) => 2,
            Self::Working(change) if change.one_sided().is_none() => 2,
            _ => 1,
        }
    }
}

enum Frame {
    Missing,
    Error(String),
    Image(Arc<RenderImage>),
}

impl Frame {
    fn fits_naturally(&self, previous: [u32; 2], bounds: [u32; 2]) -> bool {
        let Self::Image(image) = self else {
            return true;
        };
        let size = image.size(0);
        [size.width.0 as u32, size.height.0 as u32]
            .into_iter()
            .enumerate()
            .all(|(axis, value)| value < previous[axis] && value <= bounds[axis])
    }

    fn decode(
        path: &Path,
        bytes: Result<Option<Vec<u8>>, rustgit_client::git::GitError>,
        bounds: [u32; 2],
    ) -> Self {
        let bytes = match bytes {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Self::Missing,
            Err(error) => return Self::Error(error.0),
        };
        let svg = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
        crate::markdown_image::decode(&bytes, svg, bounds).map_or_else(
            || {
                Self::Error(
                    "The image is damaged, unsupported, or exceeds the preview limits.".into(),
                )
            },
            Self::Image,
        )
    }
}

#[derive(Default)]
struct Preview {
    frames: Vec<Frame>,
    one_sided: Option<OneSided>,
    title: Option<String>,
}

#[derive(Default)]
pub(crate) struct State {
    source: Option<(Repository, Target)>,
    result: Preview,
    task: Option<Task<()>>,
    cancellation: Option<Cancellation>,
    requested: Option<[u32; 2]>,
    generation: usize,
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(scope) = self.cancellation.take() {
            scope.cancel();
        }
    }
}

impl State {
    pub(crate) fn clear(&mut self, cx: &mut App) {
        self.source = None;
        self.requested = None;
        self.generation = self.generation.wrapping_add(1);
        self.cancel_load();
        Self::release_frames(std::mem::take(&mut self.result).frames, cx);
    }

    fn cancel_load(&mut self) {
        if let Some(scope) = self.cancellation.take() {
            scope.cancel();
        }
        self.task.take();
    }

    fn release_frames(old: Vec<Frame>, cx: &mut App) {
        if !old.is_empty() {
            if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                let bytes = old
                    .iter()
                    .filter_map(|frame| match frame {
                        Frame::Image(image) => image.as_bytes(0).map(<[u8]>::len),
                        _ => None,
                    })
                    .sum::<usize>();
                rustgit_client::diagnostic!("IMAGE_PREVIEW released_bytes={bytes}");
            }
            cx.defer(move |cx| {
                for frame in old {
                    if let Frame::Image(image) = frame {
                        cx.drop_image(image, None);
                    }
                }
            });
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.source.is_some()
    }

    pub(crate) fn suspend(&mut self, cx: &mut App) {
        if self.task.is_none() && self.result.frames.is_empty() {
            return;
        }
        let source = self.source.take();
        self.clear(cx);
        self.source = source;
    }

    pub(crate) fn prepare(&mut self, repo: Repository, target: Target, cx: &mut App) {
        self.clear(cx);
        self.source = Some((repo, target));
    }

    pub(crate) fn content<T: 'static>(
        &self,
        titles: Option<&[SharedString; 2]>,
        state: fn(&mut T) -> &mut Self,
        cx: &mut Context<T>,
    ) -> AnyElement {
        let owner = cx.entity().downgrade();
        let previous = self.requested;
        let generation = self.generation;
        let panes = if self.result.frames.is_empty() {
            self.source
                .as_ref()
                .map_or(1, |(_, target)| target.pane_count())
        } else {
            self.result.frames.len()
        };
        div()
            .relative()
            .flex_1()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(self.render_content(titles))
            .child(
                canvas(
                    move |area, window, cx| {
                        let [width, height] =
                            [f32::from(area.size.width), f32::from(area.size.height)];
                        if width <= 0. || height <= 0. {
                            return;
                        }
                        let dimensions = [width / panes as f32 - 32., height - 64.];
                        let bounds = dimensions.map(|dimension| {
                            const STEP: u32 = 64;
                            ((dimension.max(1.) * window.scale_factor()).ceil() as u32)
                                .div_ceil(STEP)
                                .saturating_mul(STEP)
                                .min(crate::markdown_image::MAX_DISPLAY_SIZE)
                        });
                        if previous != Some(bounds) {
                            window.defer(cx, move |_, cx| {
                                let _ = owner.update(cx, |owner, cx| {
                                    let preview = state(owner);
                                    if preview.generation == generation {
                                        preview.resize(bounds, state, cx);
                                    }
                                });
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }

    fn render_content(&self, titles: Option<&[SharedString; 2]>) -> AnyElement {
        if self.result.frames.is_empty() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(MUTED))
                .child("Loading image…")
                .into_any_element();
        }
        let comparison = self.result.frames.len() == 2;
        let one_sided = self.result.one_sided;
        div()
            .size_full()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .when_some(one_sided, |d, side| {
                d.child(crate::diff_view::one_sided_notice(side))
            })
            .when_some(self.result.title.as_ref(), |d, title| {
                d.child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .bg(rgb(CHROME))
                        .child(title.clone()),
                )
            })
            .child(div().flex().flex_1().min_h_0().children(
                self.result.frames.iter().enumerate().map(|(side, frame)| {
                    div()
                        .flex_1()
                        .w_0()
                        .min_w_0()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .when(side == 1, |pane| {
                            pane.border_l_1().border_color(rgb(0x33353b))
                        })
                        .when(comparison, |pane| {
                            pane.child(
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .bg(rgb(CHROME))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(titles.map_or_else(
                                        || {
                                            SharedString::from(if side == 0 {
                                                "Before"
                                            } else {
                                                "After"
                                            })
                                        },
                                        |titles| titles[side].clone(),
                                    )),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .p(px(16.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(match frame {
                                    Frame::Missing => div()
                                        .text_color(rgb(MUTED))
                                        .child("The image is unavailable in this revision.")
                                        .into_any_element(),
                                    Frame::Error(error) => div()
                                        .text_color(rgb(MUTED))
                                        .child(error.clone())
                                        .into_any_element(),
                                    Frame::Image(image) => {
                                        let size = image.size(0);
                                        img(image.clone())
                                            .size_full()
                                            .object_fit(ObjectFit::Contain)
                                            .when(one_sided.is_some(), |d| {
                                                d.max_w(px(size.width.0 as f32))
                                                    .max_h(px(size.height.0 as f32))
                                            })
                                            .into_any_element()
                                    }
                                }),
                        )
                }),
            ))
            .into_any_element()
    }
}

impl State {
    fn resize<T: 'static>(
        &mut self,
        bounds: [u32; 2],
        state: fn(&mut T) -> &mut Self,
        cx: &mut Context<T>,
    ) {
        if self.requested == Some(bounds) {
            return;
        }
        let Some((repo, target)) = self.source.clone() else {
            return;
        };
        let previous = self.requested.replace(bounds);
        if self.task.is_none()
            && previous.is_some_and(|previous| {
                self.result
                    .frames
                    .iter()
                    .all(|frame| frame.fits_naturally(previous, bounds))
            })
        {
            return;
        }
        self.cancel_load();
        let scope = Cancellation::new();
        self.cancellation = Some(scope.clone());
        let executor = cx.background_executor().clone();
        self.task = Some(cx.spawn(async move |owner, cx| {
            if previous.is_some() {
                executor.timer(Duration::from_millis(120)).await;
            }
            let result = executor
                .spawn(async move { scope.run(|| load(&repo, target, bounds)) })
                .await;
            let _ = owner.update(cx, |owner, cx| {
                if std::env::var_os("RUSTGIT_WATCH_DIAGNOSTICS").is_some() {
                    rustgit_client::diagnostic!(
                        "IMAGE_PREVIEW sides={} decoded={} change={:?}",
                        result.frames.len(),
                        result
                            .frames
                            .iter()
                            .filter(|frame| matches!(frame, Frame::Image(_)))
                            .count(),
                        result.one_sided,
                    );
                }
                let state = state(owner);
                let previous = std::mem::replace(&mut state.result, result);
                Self::release_frames(previous.frames, cx);
                state.task.take();
                state.cancellation.take();
                cx.notify();
            });
        }));
    }
}

impl Client {
    pub(super) fn start_image_preview(&mut self, target: Target, cx: &mut Context<Self>) {
        if let Some(repo) = self.repo.clone() {
            self.editors.images.prepare(repo, target, cx);
        }
    }
}

fn load(repo: &Repository, target: Target, bounds: [u32; 2]) -> Preview {
    use crate::markdown_image::MAX_FILE;

    let local = |path: &Path| {
        Frame::decode(
            path,
            repo.read_project_asset(path, MAX_FILE).map(Some),
            bounds,
        )
    };
    match target {
        Target::Project(path) => Preview {
            frames: vec![local(&path)],
            one_sided: None,
            title: None,
        },
        Target::Revision(source) => Preview {
            frames: vec![Frame::decode(
                source.path(),
                source.read(repo, MAX_FILE),
                bounds,
            )],
            ..Preview::default()
        },
        Target::Diff(sides) => {
            let [before, after] = sides.each_ref().map(|source| {
                source.as_ref().map_or(Frame::Missing, |source| {
                    Frame::decode(source.path(), source.read(repo, MAX_FILE), bounds)
                })
            });
            let (frames, one_sided) = match (before, after) {
                (Frame::Missing, after) if !matches!(after, Frame::Missing) => {
                    (vec![after], Some(OneSided::Added))
                }
                (before, Frame::Missing) if !matches!(before, Frame::Missing) => {
                    (vec![before], Some(OneSided::Removed))
                }
                (before, after) => (vec![before, after], None),
            };
            let title = one_sided.and_then(|side| {
                let source = sides[usize::from(side == OneSided::Added)].as_ref()?;
                Some(format!(
                    "{}  {}",
                    if side == OneSided::Added {
                        "After"
                    } else {
                        "Before"
                    },
                    source.path().display()
                ))
            });
            Preview {
                frames,
                one_sided,
                title,
            }
        }
        Target::Working(change) => {
            let original = change.original_path.as_deref().unwrap_or(&change.path);
            let before = || {
                Frame::decode(
                    original,
                    repo.read_revision_asset("HEAD", original, MAX_FILE),
                    bounds,
                )
            };
            let one_sided = change.one_sided();
            let frames = match one_sided {
                Some(OneSided::Added) => vec![local(&change.path)],
                Some(OneSided::Removed) => vec![before()],
                None => vec![before(), local(&change.path)],
            };
            let title = one_sided.map(|side| match side {
                OneSided::Added => format!("Current version  {}", change.path.display()),
                OneSided::Removed => format!("Base version  {}", original.display()),
            });
            Preview {
                frames,
                one_sided,
                title,
            }
        }
    }
}
