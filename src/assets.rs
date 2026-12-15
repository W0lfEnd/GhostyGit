use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

pub struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(match path {
            "search-multiline" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/search-multiline.svg"
            ))),
            "search-filter" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/search-filter.svg"
            ))),
            "pin-tab" => Some(Cow::Borrowed(include_bytes!("../assets/icons/pin-tab.svg"))),
            "group-by" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/group-by.svg"
            ))),
            "window-minimize" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/window-minimize.svg"
            ))),
            "window-maximize" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/window-maximize.svg"
            ))),
            "window-restore" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/window-restore.svg"
            ))),
            "window-close" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/window-close.svg"
            ))),
            "markdown-split" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/markdown-split.svg"
            ))),
            "copy-revision" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/copy-revision.svg"
            ))),
            "create-patch" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/create-patch.svg"
            ))),
            "cherry-pick" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/cherry-pick.svg"
            ))),
            "diff-accept-right" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/diff-accept-right.svg"
            ))),
            "diff-append-right" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/diff-append-right.svg"
            ))),
            "diff-accept" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/diff-accept.svg"
            ))),
            "diff-append" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/diff-append.svg"
            ))),
            "intelli-sort" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/intelli-sort.svg"
            ))),
            "stash" => Some(Cow::Borrowed(include_bytes!("../assets/icons/stash.svg"))),
            "question-dialog" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/question-dialog.svg"
            ))),
            "shelve" => Some(Cow::Borrowed(include_bytes!("../assets/icons/shelve.svg"))),
            "unshelve" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/unshelve.svg"
            ))),
            "current-branch-plain" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/current-branch-plain.svg"
            ))),
            "favorite" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/favorite.svg"
            ))),
            "not-favorite" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/not-favorite.svg"
            ))),
            "branch-folder" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/branch-folder.svg"
            ))),
            "add" => Some(Cow::Borrowed(include_bytes!("../assets/icons/add.svg"))),
            "worktree" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/worktree.svg"
            ))),
            "current-branch" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/current-branch.svg"
            ))),
            "warning-dialog" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/warning-dialog.svg"
            ))),
            "error-dialog" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/error-dialog.svg"
            ))),
            "push-details" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/push-details.svg"
            ))),
            "push-edit" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/push-edit.svg"
            ))),
            "push-expand" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/push-expand.svg"
            ))),
            "push-collapse" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/push-collapse.svg"
            ))),
            "push-help" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/push-help.svg"
            ))),
            "file-yaml" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-yaml.svg"
            ))),
            "file-github" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-github.svg"
            ))),
            "file-markdown" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-markdown.svg"
            ))),
            "file-image" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-image.svg"
            ))),
            "file-json" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-json.svg"
            ))),
            "file-xml" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-xml.svg"
            ))),
            "file-rust" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-rust.svg"
            ))),
            "file-javascript" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-javascript.svg"
            ))),
            "file-typescript" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-typescript.svg"
            ))),
            "file-python" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-python.svg"
            ))),
            "file-java" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-java.svg"
            ))),
            "file-csharp" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-csharp.svg"
            ))),
            "file-c" => Some(Cow::Borrowed(include_bytes!("../assets/icons/file-c.svg"))),
            "file-cpp" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-cpp.svg"
            ))),
            "file-go" => Some(Cow::Borrowed(include_bytes!("../assets/icons/file-go.svg"))),
            "file-php" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-php.svg"
            ))),
            "file-sql" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-sql.svg"
            ))),
            "file-shell" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-shell.svg"
            ))),
            "file-powershell" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-powershell.svg"
            ))),
            "file-kotlin" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-kotlin.svg"
            ))),
            "file-ruby" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-ruby.svg"
            ))),
            "file-swift" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-swift.svg"
            ))),
            "file-lua" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-lua.svg"
            ))),
            "file-html" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-html.svg"
            ))),
            "file-css" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/file-css.svg"
            ))),
            "tag-ref" => Some(Cow::Borrowed(include_bytes!("../assets/icons/tag-ref.svg"))),
            "branch" => Some(Cow::Borrowed(include_bytes!("../assets/icons/branch.svg"))),
            "changes" => Some(Cow::Borrowed(include_bytes!("../assets/icons/changes.svg"))),
            "check" => Some(Cow::Borrowed(include_bytes!("../assets/icons/check.svg"))),
            "close" => Some(Cow::Borrowed(include_bytes!("../assets/icons/close.svg"))),
            "commit" => Some(Cow::Borrowed(include_bytes!("../assets/icons/commit.svg"))),
            "diff" => Some(Cow::Borrowed(include_bytes!("../assets/icons/diff.svg"))),
            "down" => Some(Cow::Borrowed(include_bytes!("../assets/icons/down.svg"))),
            "eye" => Some(Cow::Borrowed(include_bytes!("../assets/icons/eye.svg"))),
            "fetch" => Some(Cow::Borrowed(include_bytes!("../assets/icons/fetch.svg"))),
            "file" => Some(Cow::Borrowed(include_bytes!("../assets/icons/file.svg"))),
            "folder" => Some(Cow::Borrowed(include_bytes!("../assets/icons/folder.svg"))),
            "menu" => Some(Cow::Borrowed(include_bytes!("../assets/icons/menu.svg"))),
            "more" => Some(Cow::Borrowed(include_bytes!("../assets/icons/more.svg"))),
            "notifications" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/notifications.svg"
            ))),
            "pull" => Some(Cow::Borrowed(include_bytes!("../assets/icons/pull.svg"))),
            "get-from-branch" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/get-from-branch.svg"
            ))),
            "push" => Some(Cow::Borrowed(include_bytes!("../assets/icons/push.svg"))),
            "refresh" => Some(Cow::Borrowed(include_bytes!("../assets/icons/refresh.svg"))),
            "revert" => Some(Cow::Borrowed(include_bytes!("../assets/icons/revert.svg"))),
            "right" => Some(Cow::Borrowed(include_bytes!("../assets/icons/right.svg"))),
            "search" => Some(Cow::Borrowed(include_bytes!("../assets/icons/search.svg"))),
            "settings" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/settings.svg"
            ))),
            "up" => Some(Cow::Borrowed(include_bytes!("../assets/icons/up.svg"))),
            "vcs-rail" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/vcs-rail.svg"
            ))),
            "commit-rail" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/commit-rail.svg"
            ))),
            "project-rail" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/project-rail.svg"
            ))),
            "app-logo" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/wispgit-ghost.svg"
            ))),
            "branches-label" => Some(Cow::Borrowed(include_bytes!(
                "../assets/icons/branches-label.svg"
            ))),
            _ => None,
        })
    }
    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
