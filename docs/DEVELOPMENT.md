# GhostyGit development guide

[Overview](../README.md) · [Performance measurements](benchmarks/README.md) · [Third-party notices](../THIRD_PARTY_NOTICES.md)

Run commands from the repository root in PowerShell 7. The native tests use Windows APIs, Python, and the compiled application. Some reference tests also need a separate Rebased source checkout and runtime under `.references`. These local dependencies are excluded from the repository.

## Current operations

- Edit UTF-8 files from Project or Jump to Source.
- Save all changed file tabs with Ctrl+S, including when Log is active.
- Save changed file tabs when another application receives focus.
- Undo consecutive typing or deletions as one command, with separate groups after navigation and newline deletion.
- Insert spaces to the next tab stop instead of adding four spaces at every column.
- Move or select by words with Ctrl+Left/Right, and delete words with Ctrl+Backspace/Delete.
- Use smart Home/End and extend selections with Shift+Home/End or Shift+Up/Down.
- Highlight keywords in Rust and 16 other languages in file editors and diffs.
- Show visible line numbers and select whole lines with a click or drag.
- Keep line numbers fixed when the file scrolls horizontally.
- Keep separate file tabs, move them with the mouse, and close them with the cross or Ctrl+F4.
- Keep closed file drafts, Undo history, caret, selection, and scroll state in a bounded document cache.
- Save changed documents before the application exits. A save error keeps the application open.
- Restore the last available repository at startup.
- If there is no recent repository, show New Project, Open, and Clone Repository on the welcome screen.
- Hide groups without files in Changes. Show empty folders without an expand control in Project.
- Show the load state of commit changes. Scroll long file lists with the scrollbar.
- Open commit changes in a separate Repository Diff tab. Highlight inline insertions and deletions, including spaces.
- View Markdown as source, as a preview, or in both panes. The preview uses unsaved text.
- Open a commit context menu with the right mouse button, Shift+F10, or the Menu key.
- Copy commit hashes, export patches, check out revisions, compare local files, and create branches or tags from the selected commit.
- Cherry-pick or revert a commit, or reset the current branch with Soft, Mixed, Hard, or Keep.
- Reject a reset confirmation after the repository, current branch, or HEAD changes.
- Preserve UTF-8 BOM and line endings, and refuse saves after external file changes.
- Reload clean file tabs after external changes and retain drafts in unsaved tabs.
- Undo and redo external text updates with changed ranges and a fixed limit for history memory.
- Resolve external changes to dirty files through a native File Cache Conflict question.
- Load the current disk file or keep the memory text without writing the file.
- Compare disk and memory text in a native window with an editable memory pane.
- Keep comparison scroll positions synchronized across insertions and deletions.
- Apply disk blocks to memory, or hold Ctrl to append a modified block.
- Undo or redo a block transfer as one edit.
- Apply selected disk blocks with Ctrl+Alt+R from either comparison pane.
- Undo all changes from one selection with one command.
- Keep history data for changed ranges without retaining the unchanged text between them.
- Share text, line metadata, undo history, and the text budget between views of the same document.

- Open a local repository.
- Search branch actions, retain search preferences, and scroll branch selection with the keyboard.
- Group branches by directory and retain favorite branches for each project.
- Browse tags and five recent branches, with separate folder groups and retained visibility choices.
- Rename local branches and keep or remove upstream tracking.
- Delete local branches and restore their revisions and upstream tracking from notifications.
- Inspect discarded commits in View Commits, open file diffs, and restore the deleted branch.
- Select multiple commits with Ctrl and Shift, then inspect their combined file changes.
- Navigate branch folders with Left, Right, Up, Down, Home, and End.
- Compare a branch or tag with the current working tree.
- Swap the comparison sides and retain the choice for each project.
- Select comparison files with Ctrl and Shift, including files inside collapsed folders.
- Use Alt+Shift+Left and Alt+Shift+Right to move between comparison files.
- Copy selected comparison files from the source branch with Get from Branch.
- Shelve selected changes without changing unrelated staged files or Git stashes.
- Preview, rename, apply, pop, delete, and restore shelves.
- Merge branches and tags into the current branch.
- Use Smart Merge to save local changes and restore their staged and working versions.
- Complete a merge after conflict resolution.
- Retry the merge commit after a hook error.
- Read local changes and select files for a commit.
- Open the Changes context menu with the mouse, Menu key, or Shift+F10.
- Copy absolute paths, file names, and paths from the content or Git root through the Copy popup.
- Copy absolute paths directly with Ctrl+Shift+C in Changes.
- Add selected files to Git and open their diff or source from that menu.
- Roll back selected changes through a separate dialog with independent file checkboxes.
- Keep local copies of added files unless their deletion option is selected.
- Update local changes and open previews after external file changes.
- Read working changes and commit diffs.
- Compare changes in two columns with aligned lines.
- Commit selected files and preserve unrelated staged changes.
- Fetch, pull, and push with the system Git configuration.
- Preview outgoing commits and their files in a separate native Push dialog.
- Open the Push dialog after Commit and Push.
- Edit the push target, select a remote, and define a new remote.
- Push a selected local branch without checking it out or changing working files.
- Restore a separate commit message for each repository after switching or restarting.
- Read paged history and commit file trees.
- Read colored reference labels and compact commit folders with file counts.
- Search commit messages and hashes across the history.
- Filter history by branches, multiple branch patterns, and excluded branch names.
- Search full commit messages with Regex and Match Case options.
- Filter authors by name, aliases, or the current Git user.
- Filter commit dates by recent periods or a custom period with a calendar.
- Select paths through text or a tree of tracked files and folders.
- Sort history with Rebased IntelliSort/Bek or commit dates.
- Follow first parents and hide merge commits through Graph Options.
- Read conflicts and accept either side with the correct rebase and stash semantics.
- Create stashes with Keep index and Include untracked.
- Apply, pop, drop, and clear stashes through their context menu.
- Edit a merge result in a separate native window with three columns.
- Read live Git progress and open background task details from the status bar.
- Cancel long reads through their progress indicator.

The history keeps up to eight pages in the UI cache with a target data budget of 4 MiB.
The cache retains one larger page on its own.
Older pages and their graph data use a temporary disk cache.
IntelliSort reads the complete graph before it applies filters.
Its temporary workspace contains compact node indexes and timestamps, without commit messages or diffs.
The compact graph and Bek order use read-only mapped files.
Filters reuse the current graph without a heap copy of its arrays.
Changes to refs, shallow boundaries, replacements, or grafts replace this cache.
The sorted object IDs use a temporary file.
The sorter releases its heap workspace before it returns the first page.
Sorting still needs temporary memory proportional to the graph size.

Progress appears after 300 ms. Network progress uses Git stderr and the reference stage weights.
The indicator starts without a percentage until Git reports a known stage.
The view keeps one current snapshot and one queued notification.
Indeterminate animation uses 20 frames per second. The animation timer stops after the task finishes.
Write cancellation and full visual parity remain in progress.

Automatic refresh uses native filesystem events with a bounded queue.
Working file changes preserve the loaded history and selected commit.
The watcher also monitors Git metadata outside linked worktrees.

The changes list sorts file names naturally and shows each parent path separately.
Sorting runs on the Git worker. Encoded paths share one temporary text buffer.
Valid files keep their selection after status updates.

| Changes list shortcut | Action |
| --- | --- |
| Up or Down | Move the selection |
| Shift with Up or Down | Extend the selection |
| Ctrl with a click | Add or remove one selected row |
| Space | Include or exclude selected changes |
| Enter or Ctrl+D | Open the selected file diff |
| Left or Right | Navigate or expand groups |
| Home or End | Select the first or last visible row |

A single click selects a file. A double click opens its diff.

## Development

```powershell
cargo test --no-default-features
cargo check --all-targets
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

The fragment view tests use the GPUI test context.
They cover shared editing, nested ranges, undo, line numbers, UTF-16, and budget failures.
The `ui-tests` feature enables the GPUI test tools for this command.

```powershell
.\scripts\cargo.ps1 -CargoArguments @('test','--features','ui-tests','--bin','ghostygit','input::tests')
```

The Git workflow tests create temporary local repositories.
They do not push to external remotes.

The native smoke test creates its own repository and commits selected changes through the application window.
It also tests a multiline commit message with Ukrainian text and an emoji.
It saves screenshots and process memory measurements in `artifacts/ui-smoke`.

```powershell
.\scripts\ui-smoke.ps1
```

The file conflict test covers linked editing, shared undo, and external file changes.
The comparison scroll test covers insertions, deletions, horizontal scrolling, and F7 navigation through the native window.
It also tests gutter actions for inserted and deleted blocks.
It records memory at each window stage and tests idle work after closure.

```powershell
.\scripts\file-conflict-smoke.ps1
.\scripts\conflict-scroll-smoke.ps1
.\scripts\diff-selection-smoke.ps1
.\scripts\diff-alignment-smoke.ps1
.\scripts\diff-folding-smoke.ps1
.\scripts\editor-refresh-smoke.ps1
```

These six tests use a separate Windows desktop without switching the visible desktop.
The runner starts a dedicated PowerShell process and keeps its screenshots in `artifacts`.
The alignment test covers padding, forced sync, independent scroll, menu actions, and grouped undo.
The folding test covers nested contexts, paired expansion, caret protection, edits, scrolling, and saved text.

The keyword syntax test checks the C# and Rust colors in native editors and diffs.
Each visible line uses a static keyword list for its file type. Python with Pillow checks the pixels.

```powershell
.\scripts\native-desktop.ps1 -TestScript scripts/keyword-syntax-smoke.ps1 -OutputPath artifacts/keyword-syntax-native.log
```

The undo test compares 78 text, caret, and selection states with 16 focused native Rebased command sequences.
It covers typing, Unicode, selection replacement, deletion direction, Enter, and tab stops.
The test retains the Git index and HEAD.

```powershell
.\scripts\editor-undo-smoke.ps1
```

Undo history retains edit order for fragment markers and charges retained buffer capacity against its 4 MiB budget.
Undo and Redo first restore a changed caret or selection before they change text, as in the reference default.
The restoration step retains the document revision, shared text, and history stacks.

```powershell
.\scripts\reference-caret-smoke.ps1
.\scripts\editor-caret-smoke.ps1
```

The focused history fixture covers 108 states across 18 scenarios, including transparent caret movement.
GPUI tests cover all 108 states. The native client test covers the 94 states that use the default setting.
Advanced Settings and the remaining IME behavior remain in the task queue.

Typing and deletion history use frames of repeated edits and one payload buffer.
Scalar frames read UTF-8 widths from that buffer. Undo and Redo share the stream with cursor and fragment mapping.
Common typing and adjacent deletion groups change text with one replacement and retain each original marker update.
The history budget includes the capacity of both stacks before they receive a moved group.

The native long-history fixture contains four groups of 30,000 edits and twelve text, caret, and selection states.
It covers typing, Backspace, Delete, and alternating deletion directions.

```powershell
.\scripts\reference-long-history-smoke.ps1
.\scripts\editor-long-history-smoke.ps1
```

A 30,000-character typing group retains about 33 KB of history and returns to its initial text with one Undo.
A separate test records 898,779 Unicode edits with 2,097,151 payload bytes and eight bytes of event code.
Line indices and maximum width update from changed rows during normal editing.

Diff transfers retain editor state only when the target editor owns focus.
Undo from another panel maps its current selection through the edit instead of restoring the source panel state.
The reference fixture covers 27 states. The native test compares positions, selection, text hashes, and the unchanged disk file.

```powershell
.\scripts\reference-diff-history-smoke.ps1
.\scripts\diff-history-smoke.ps1
```

Diff history removes matching prefixes and suffixes and releases their unused buffer capacity.
A test with 500,000 matching prefix characters retains two changed bytes in the journal.

External replacements follow the reference rules for caret positions and selection markers.
Minimized insertions retain their original boundaries for the first marker update.
Whitespace insertion can move the caret independently from the selection.
Whole replacements map the caret to the corresponding line and logical column.
The line matcher borrows text and uses temporary arrays. The history retains changed fragments.

The reference fixture contains 921 cases and 3,684 states, including narrowed reverse changes and repeated lines.

```powershell
.\scripts\reference-editor-mapping-smoke.ps1
.\scripts\editor-mapping-smoke.ps1
```

Large ambiguous line changes, CRLF boundaries, and mapping across all shared editor views remain in the task queue.

The indentation test compares 98 text, caret, and selection states with 32 native Rebased scenarios.
It covers Tab, Shift+Tab, reversed selections, line boundaries, mixed whitespace, Unicode, undo, and redo.
The reference probe opens and focuses a real FileEditor before it records each command.

```powershell
.\scripts\reference-indent-smoke.ps1
.\scripts\editor-indent-smoke.ps1
```

Indentation history uses a compact stream and reconstructs the document in one pass.
A test of 100,000 lines retains less than 400,000 bytes of history.
File-specific indentation settings remain in the task queue. The current indent size is four spaces.

The clipboard comparison test uses a separate executable with the `native-tests` feature.
Build and copy the executable before you start the test.
Cargo integration tests can replace the executable in `target/debug`.

```powershell
.\scripts\cargo.ps1 -CargoArguments @('build','--features','native-tests')
New-Item -ItemType Directory -Force artifacts/clipboard-test-bin
Copy-Item -LiteralPath target/debug/ghostygit.exe -Destination artifacts/clipboard-test-bin/ghostygit.exe
.\scripts\clipboard-diff-smoke.ps1
.\scripts\diff-settings-smoke.ps1
```

The test reads clipboard text from its fixture file.
It requires a startup marker before it opens the comparison.
It does not read or change the system clipboard.
The normal build uses the GPUI clipboard API.

The `native-tests` feature keeps the normal GPUI executor and adds the isolated clipboard provider.
The `ui-tests` feature enables GPUI test support for unit tests.
Native window tests require `native-tests` without `ui-tests`.
GPUI 0.2.2 changes shutdown waits with test support and a real platform dispatcher.

The native test covers whole documents, selected text, nested comparisons, shared undo, readonly content, and transfers in both directions.
It also tests empty text, CRLF conversion, size limits, mode separation, and closure of nested windows.
It reopens 1 MiB of text 20 times and records memory use and idle CPU after closure.
This total exceeds the shared text budget and tests its release after closure.
It compares content hashes and saved text with the expected values.
This test does not prove system clipboard integration or complete visual parity with Rebased.

The editor comparison keeps change boundaries instead of a patch and an object for each line.
Git supplies a patch without context for this comparison.
The editor already owns both documents and shows their unchanged lines.
Equal documents skip Git.
The captured patch limit remains 2 MiB.
The comparison does not use the 100,000-row limit of the general patch preview.
F7 and Shift+F7 select a change from the active caret and move both carets.

The File Cache Conflict and clipboard viewers share alignment.
The application saves alignment and the separate DEFAULT and BLANK expansion defaults in `diff-settings.json` under its data directory.
Sync remains separate for each place and resets to true after a restart.
Each viewer keeps the expansion state of its existing regions.
New regions use the current expansion default.

The background writer keeps one active save and the latest pending value.
The application saves the latest value during shutdown.
If the settings file is damaged, the application retains the file and shows an error.

The settings test covers these cases:

- The active caret and pane determine toolbar availability.
- Open viewers share alignment and sync within their scopes.
- Expansion defaults survive restarts.
- The shutdown handler saves settings or reports an error.
- The writer retains a damaged settings file.

The test preserves the fixture index and HEAD.

For memory measurements, build the executable with `--release --features native-tests`.
Copy `target/release/ghostygit.exe` to a directory inside `artifacts`.
Set `RUSTGIT_CLIPBOARD_TEST_EXECUTABLE` to the absolute path of this copy.
Set `RUSTGIT_CLIPBOARD_TEST_ARTIFACT_NAME` to a name such as `clipboard-compact-release`.
Run `scripts/clipboard-diff-smoke.ps1`.
The result records the executable hash, memory, handles, threads, CPU, and elapsed time.
The test also covers navigation and transfer near line 500,000 in a nested comparison.
Before you open the normal application, build the release executable without the `native-tests` feature.

If the main executable is open, use a separate directory for final artifacts.
Keep the build cache in `target` with `build.build-dir`.

```powershell
$taskBuildCache = (Join-Path (Get-Location) 'target').Replace('\','/')
.\scripts\cargo.ps1 -CargoArguments @('build','--release','--target-dir','artifacts/cargo-output','--config',('build.build-dir="{0}"' -f $taskBuildCache))
```

Use the absolute workspace path for `build.build-dir`.
The six editor tests can use this executable through `RUSTGIT_NATIVE_TEST_EXECUTABLE`.

The window movement test makes sure that caption presses reach the Windows move command.
It uses keyboard move mode to move the main window and Push dialog.
It also tests caption double clicks and popup controls.
The user also tested physical mouse dragging of the main window.

```powershell
.\scripts\window-drag-smoke.ps1
```

The diagnostic test closes stderr before it sends caption input and refreshes the repository.
The application must continue to respond after its launcher closes the diagnostic pipe.

```powershell
.\scripts\closed-diagnostics-smoke.ps1
```

The menu test uses local repositories and a local remote.
It tests branch switching, retained form errors, keyboard controls, worktrees, and revision checkout.
It also tests cloning, recent projects after restart, and external file changes in the Project tree.

```powershell
.\scripts\navigation-menu-smoke.ps1
```

The branch menu test creates 1,200 additional branches.
It tests action search, saved preferences, and keyboard selection across the list.
It also tests popup resizing, saved dimensions, and Restore Popup Size.
The menu caches branch indices. It paints visible rows without copying all branch names.

```powershell
.\scripts\branch-menu-smoke.ps1
```

The grouped branch test opens nested paths with the keyboard and switches directory grouping.
It tests favorite exclusions, retained choices after restart, and a failed preference save.
A slow filesystem monitor also tests a favorite save followed immediately by checkout.
Favorite files retain up to 1,024 changes to the initial choices within 128 KiB.
The menu retains indices and offsets. Sorting uses temporary UTF-16 data.

```powershell
.\scripts\branch-groups-smoke.ps1
```

The menu state test changes favorites rapidly and closes the window before the background save.
It also tests write failures, retries, project switching, and restored tree groups.
Background saves wait for a 25 ms pause. Closing writes the latest state.
A failed final save retains the window and the unsaved choices.

```powershell
.\scripts\branch-state-smoke.ps1
.\scripts\repository-menu-smoke.ps1
```

The repository menu test reorders recent projects while the popup stays open and retains the selected project.
It also removes the selected entry and opens projects with the mouse.

The reference menu test opens tags, creates a branch from an annotated tag, and restores visibility choices.
It tests name collisions, failed checkout, and a saved previous branch without a reflog.

```powershell
.\scripts\reference-menu-smoke.ps1
```

The rename test changes current and inactive branch names and tests retained upstream configuration.
It also tests duplicate names, Cancel, a locked configuration, and a partial rename from a hook.
The partial result retains the new branch name and shows the Git error.

```powershell
.\scripts\rename-branch-smoke.ps1
```

The branch merge test covers fast-forward and Smart Merge through native windows.
It tests Cancel and conflict resolution.
It also tests a failed commit hook and a retry.

The test removes and restores the merged branch.
It makes sure that staged changes and working changes retain their content.
It also makes sure that an existing stash retains its content.

```powershell
.\scripts\branch-merge-smoke.ps1
```

The comparison test opens branches and tags against the working tree.
It tests swapped sides and retained preferences.
It also tests preview closure and a return to Project.
A failed save retains the error until a successful retry.
The test makes sure that comparison does not change repository content.

```powershell
.\scripts\branch-compare-smoke.ps1
```

The comparison watcher test edits the selected working file outside the client.
It tests retained scroll, swapped sides, an open menu, and a closed preview.
It also tests recovery after file removal and the final content after rapid writes.
Unchanged content skips Git diff. Unrelated events do not read the preview.

```powershell
.\scripts\comparison-watch-smoke.ps1
```

The comparison selection test uses Ctrl and Shift with the mouse and keyboard.
It tests collapsed folders, Select All, renamed files, and retained selection after Swap.
It also tests a failed save and file navigation within the selected group.
When the current file remains selected, selection changes retain its preview.

```powershell
.\scripts\comparison-selection-smoke.ps1
```

The Get from Branch test copies selected source files into the working tree and index.
It tests Cancel, stale files, multiple selection, Swap, renames, additions, deletions, and retry after a Git error.
It also makes sure that HEAD and unrelated local changes stay intact.

```powershell
.\scripts\comparison-get-smoke.ps1
```

The Shelf test saves selected files and opens their diff.
It tests Rename, Delete, Cancel, Restore, Pop, Already Unshelved, and restart.
It also makes sure that HEAD, unrelated local changes, and Git stashes stay intact.

```powershell
.\scripts\shelf-smoke.ps1
```

Shelf uses private Git objects and refs. Rebased patch import and export remain open.

The stash actions test creates a stash through the native dialog with keyboard options.
It tests Apply, Pop, Drop, Clear, Yes, No, duplicate objects, and changed branches.
It also makes sure that stale confirmations keep newly added stashes.

```powershell
.\scripts\stash-actions-smoke.ps1
```

The deletion test removes an unmerged local branch and restores its revision and upstream.
It tests occupied names, retries, and Git warnings after a partial configuration change.

```powershell
.\scripts\delete-branch-smoke.ps1
```

The deleted branch review test opens a native dialog, reads commit files, and opens a diff.
It tests Cancel, a failed restore, a retry, and 2,401 commits across stored history pages.

```powershell
.\scripts\deleted-review-smoke.ps1
```

The commit selection test combines disjoint commits, follows rename chains, and opens separate addition and deletion diffs.
It tests Ctrl, Shift, Ctrl+Shift, Ctrl+Space, and Ctrl+A through the native dialog.

```powershell
.\scripts\commit-selection-smoke.ps1
```

The branch keyboard test visits folders, expands nested paths, and returns from a submenu with Escape.
It tests text editing with Ctrl+F and a mouse click, then resumes tree navigation.
It also retains the selected folder after an external reference update.

```powershell
.\scripts\branch-keyboard-smoke.ps1
```

The selected branch test publishes a branch from its menu and changes the push target.
It makes sure that HEAD, the index, and working files stay unchanged.

```powershell
.\scripts\selected-branch-push-smoke.ps1
```

The draft test switches projects, restarts the application, and commits restored messages.
It also tests edits during a commit and a failed draft save during closing.
Drafts use project files in application data. The UI retains the active message.
Background saves wait for a 500 ms pause in text input.
Closing flushes the latest message. A save error keeps the window open and retains its text.

```powershell
.\scripts\commit-draft-smoke.ps1
```

The history test scrolls through 6,000 commits and restores an evicted page.
It also finds the oldest commit through the search field and records process memory.

```powershell
.\scripts\history-smoke.ps1
```

The log filter test uses the native menus to select branches and text options.
It also tests hash lists, cancellation, and external branch updates without changes to local files.

```powershell
.\scripts\log-filter-smoke.ps1
```

The log details test combines authors, dates, paths, and text filters.
It also tests calendar keys, folder selection, cancellation, and local file preservation.

```powershell
.\scripts\log-details-smoke.ps1
```

The graph options test compares Bek order, First Parent, No Merges, and Reset filters through the native menus.
The benchmark measures the first Bek page and process memory on 100,000 linear commits.
Its private memory samples use a 100 ms interval. GPU and Git subprocess memory are outside this measurement.

```powershell
.\scripts\log-sort-smoke.ps1
.\scripts\log-sort-benchmark.ps1
```

Filtered history uses the two passes from Rebased DottedFilterEdgesGenerator.
Display edges keep their dash style across disk pages. Commit objects retain their original parents.
First Parent starts at branch tips and graph heads. Internal tags do not start another first-parent path.
Filters share one compact graph and one Bek order through read-only mapped files.
The cache records the repository, refs, shallow boundaries, replacement refs, and graft contents.
Full graph geometry remains in progress.

The filtered graph test selects 10,000 rows from 100,000 commits through the native UI.
It measures memory and latency, then tests page eviction, disk restoration, graph reuse, and idle activity.
The cache uses an eight-page limit and a 4 MiB byte target.

```powershell
.\scripts\filtered-graph-smoke.ps1
```

The Bek fixtures use the original Java sorter classes from the pinned reference.
The Rust tests read their stored results without Java.
To regenerate these fixtures, run the following command with the local reference and its bundled JBR.

```powershell
python scripts/bek-reference-fixtures.py
```

The progress test uses isolated transports and hooks to hold Git at known stages.
It tests background details, read cancellation, native modal ownership, and completion.
It also records animation CPU time and process memory after idle.

```powershell
.\scripts\progress-smoke.ps1
```

The watcher test creates and removes an external file, updates an open preview, and creates an external commit and branch.
It also makes sure that the idle application does not continue to refresh.

```powershell
.\scripts\watch-smoke.ps1
```

The changes test uses keyboard and mouse selection, toggles inclusion, opens previews, and commits selected files.
It also makes sure that an external status update preserves the selection.

```powershell
.\scripts\changes-smoke.ps1
```

The push test opens the native dialog, selects a commit, cancels, and pushes to a local bare repository.
It also runs Commit and Push and records memory after repeated dialog openings.

```powershell
.\scripts\push-smoke.ps1
```

The target test edits a branch, sets its upstream, and adds remotes with both states of the Fetch remote option.
It also closes the form during URL validation and makes sure that the remote configuration stays unchanged.

```powershell
.\scripts\push-target-smoke.ps1
```

Git reads stop their command trees after cancellation or a superseding request.
Cancellation also stops blocked input and output without waiting for the command timeout.
Active commits, pushes, and other writes continue after read requests change.

The cancellation test uses a local transport with two helper processes.
It cancels URL validation through the native window and then adds a valid local remote.
It saves process exit results and timings in `artifacts/cancellation-smoke`.

```powershell
.\scripts\cancellation-smoke.ps1
```

The Force Push test replaces a divergent branch in its local remote.
It tests cancellation, confirmation, a protected target, and saved choices after a restart.
Other targets still need confirmation.

```powershell
.\scripts\force-push-smoke.ps1
```

Force Push uses the previewed revision and a lease on the previewed remote revision.
The default protection blocks Force Push to `main` and `master`.
Saved choices belong to one project and one remote and branch pair.
Windows stores these preferences in `%APPDATA%/GhostyGit/projects`. Existing installations can continue using `%APPDATA%/RustGit`.
`RUSTGIT_DATA_DIR` overrides the directory for isolated tests.

The Push dialog still needs branch completion, multiple commit selection, file diffs, full commit messages, and editable protection rules.
Functional correctness takes priority over visual polish during implementation.

Merge commits block unresolved conflicts and ask for approval before excluding changed files.
They preserve excluded staged content after a commit or a hook error.
The commit message stays available after a failed attempt.
The status bar keeps the operation result during automatic refresh.
Notifications retain the full Git report.
The Conflicts window opens from the status bar.
Accept Yours and Accept Theirs use the reference side mapping for merge, rebase, and stash restore.
The merge editor loads one file with a 2 MiB limit for each text version.
It supports UTF-8 text, undo, redo, and manual changes to the result.
The editor shapes only visible rows and bounds its edit history to 4 MiB and 512 changes.
Saving stages the result through Git and preserves unrelated staged files.
An external file edit or conflict change stops a stale save.
Binary and larger files support whole-side acceptance.
Submodule conflicts, individual change controls, automatic merging, and visual parity remain incomplete.

The sync test uses a local remote and runs Pull, a conflicting Pull, and a merge commit through the native window.
It also tests cancellation and a rejected hook before retrying the commit.

```powershell
.\scripts\sync-smoke.ps1
```

The conflict test resolves files through the native windows and tests cancellation, Ukrainian text, undo, and redo.
It also edits a file with 40,001 lines and makes sure that unrelated files stay unchanged.

```powershell
.\scripts\conflict-smoke.ps1
```

Rejected pushes to the tracked branch offer Merge, Rebase, or Cancel.
A successful update retries the push with the selected options.
The client stops after ten push attempts or an update error.
Local changes stay in a stash during an update and return with their staged content after success.
If an update leaves conflicts, the error names the stash that retains the local changes.
The native merge editor supports UTF-8 text within the size limits described above.
Saved changes remain available through View saved changes and the Stashes tab after a restart.
Finish the interrupted Git operation before restoring them.
Unstash As supports a new branch, Pop stash, and Reinstate index.
The stash preview includes tracked, staged-only, and untracked files.
An interrupted restoration needs a review before it can finish.
Mark as restored keeps the stash backup.

```powershell
.\scripts\saved-changes-smoke.ps1
```

The update method can persist across restarts.
Settings under Version Control | Git can change the method or disable automatic updates.

Automatic rebase still asks before it rewrites commits published to a protected remote branch.
A separate warning covers merge commits with changes in their combined diff.
An ordinary merge does not trigger that warning.
A changed upstream or newly published commits invalidate the earlier approval.
The temporary Merge choice keeps the saved update method.

```powershell
.\scripts\rebase-warning-smoke.ps1
```

```powershell
.\scripts\rejected-push-smoke.ps1
```
