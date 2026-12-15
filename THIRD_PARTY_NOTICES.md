# Third-party notices

GhostyGit is an independent Rust reimplementation of [Rebased](https://github.com/DetachHead/rebased).
Thanks to DetachHead, JetBrains, and the IntelliJ Platform contributors.
See [NOTICE.txt](NOTICE.txt) for the upstream attribution.
The [upstream build terms](https://github.com/DetachHead/rebased/blob/9f02ffbcfe22f35741991d51f9789eddd9a007ff/LICENSE.txt) describe the Apache-licensed software and separately licensed materials.
The Windows archive includes the license texts for Rust dependencies in `DEPENDENCIES.txt`.

The application includes icons from [Rebased at revision 9f02ffb](https://github.com/DetachHead/rebased/tree/9f02ffbcfe22f35741991d51f9789eddd9a007ff).
The bundled fonts come from the portable Rebased 1.1.24 runtime.
The vertical Branches label uses outlines from the bundled Inter font.

| Material | Source | License text |
| --- | --- | --- |
| UI icons | `DetachHead/rebased/platform/icons/src`, `platform/dvcs-impl/shared/resources/icons`, and `plugins/git4idea/backend/resources/icons` | [Apache 2.0](assets/licenses/Apache-2.0.txt) |
| Inter 3.019 fonts | Rebased 1.1.24 `jbr/lib/fonts/Inter-Regular.otf` and `Inter-SemiBold.otf` | [SIL Open Font License](assets/licenses/Inter-OFL.txt) |
| JetBrains Mono font | Rebased 1.1.24 `jbr/lib/fonts/JetBrainsMono-Regular.ttf` | [SIL Open Font License](assets/licenses/JetBrainsMono-OFL.txt) |

Icons retain the copyright notices in their SVG source.
Copyright JetBrains s.r.o.

The application uses GPUI 0.2.2 from Zed Industries under the Apache 2.0 license.
Local branch deletion and restoration follow `GitDeleteRefAction.kt`, `GitDeleteBranchOperation.java`, and `GitUpstreamBranches` from the Rebased reference.
The deleted branch review follows `GitBranchIsNotFullyMergedDialog.java`, `GitCommitListWithDiffPanel.java`, and `CommitListPanel.java` from that reference.
Combined commit changes follow `CommittedChangesTreeBrowser.zipChanges` from the same reference.
Working tree comparison follows `GitShowDiffWithRefAction.kt`, `GitShowDiffWithBranchPanel.kt`, and `GitBranchWorker.loadTotalDiff`.
Its panel follows `CompareBranchesDiffPanel.java` and `ChangesBrowserToolWindow.kt` from the same reference.
Comparison closure and focus follow `CloseAction.java`, `ToolWindowContentUi.java`, and `EditorTabbedContainer.kt`.
File tab names, movement, and close gestures also follow `EditorTabbedContainer.kt` from the same reference.
External file updates follow `FileDocumentManagerImpl.java`, `MemoryDiskConflictResolver.java`, and `ConflictResolverDialog.java` from that reference.
File Cache Conflict labels follow `platform/platform-api/resources/messages/UIBundle.properties` from the same reference.
Comparison scheduling follows `DiffViewerBase.java`, `SimpleDiffViewer.java`, and `ProgressUIUtil.kt` from that reference.
Synchronized scrolling follows `BaseSyncScrollable.java`, `SyncScrollSupport.java`, and `TextDiffSettingsHolder.kt` from the same reference.
The scrolling algorithm adapts these sources under the [Apache 2.0 license](assets/licenses/Apache-2.0.txt).
Copyright 2000-2025 JetBrains s.r.o. and contributors.
Block transfers adapt `SimpleDiffChangeUi.java`, `SimpleDiffViewer.java`, and `DiffUtil.java` under the same Apache 2.0 license.
Aligned diff padding follows `AlignedDiffModel.kt` under the same Apache 2.0 license.
Its scroll and menu modes follow `SyncScrollSupport.java`, `TextDiffViewerUtil.java`, and `TextDiffSettingsHolder.kt`.
Shared alignment updates follow the settings listener in `AlignedDiffModel.kt` from the same reference.
Expansion defaults and retained ranges follow `FoldingModelSupport.ExpandSuggester` under the same Apache 2.0 license.
Unchanged-region folding follows `FoldingModelSupport.java` under the same Apache 2.0 license.
Its wave separators follow `DiffLineSeparatorRenderer.java` from the same reference.
The clipboard comparison design follows `CompareClipboardWithSelectionAction.java`, `DocumentFragmentContent.java`, and `DiffContentFactoryImpl.java`.
Its window behavior follows `DiffWindowBase.java` and `DiffUtil.java` from the same reference.
Its transfer directions follow `SimpleDiffViewer.java` and `SimpleDiffChangeUi.java`.
Its difference navigation follows `PrevNextDifferenceIterableBase.java` and `SimpleDiffViewer.scrollToChange` from the same reference.
The rightward Accept and Append icons mirror the corresponding Rebased SVG icons under the same Apache 2.0 license.
Fragment range updates adapt `RangeMarkerImpl.java` under the same Apache 2.0 license.
Caret mapping adapts `CaretImpl.java`, `RangeMarkerImpl.java`, and `DocumentLineDiff.kt` from the same reference.
Line translation adapts `Diff.kt`, `MyersLCS.kt`, `Reindexer.kt`, `PatienceIntLCS.kt`, and `UniqueLCS.kt` under the same Apache 2.0 license.
Copyright 2000-2026 JetBrains s.r.o. and contributors.
The range marker test data records outputs from Rebased 1.1.24, build 263.7307.SNAPSHOT.
The divider follows `DiffDividerDrawUtil.java` and `DiffDrawUtil.java` from the same reference.
Get from Branch follows `GetVersionActionProvider`, `GitLocalCommitCompareInfo.java`, and `GitFileUtils.kt`.
Its confirmation follows `ReplaceFileConfirmationDialog.java` and `SplitByLetterPolicy.java` from the same reference.
Its toolbar and error icons come from `platform/icons/src/expui/general/download_dark.svg` and `errorDialog_dark.svg`.
The editor input implementation follows the GPUI `input.rs` example and its input handler contracts.
Log filters follow `VcsLogClassicFilterUi.kt`, `TextFilterModel.kt`, `VcsLogFilters.kt`, and `VcsLogFiltererImpl.kt` from the Rebased reference.
Branch selection follows `VcsLogBranchFilterImpl.java`, `FilterPopupComponent.java`, `MultipleValueFilterPopupComponent.java`, and `MultilinePopupBuilder.java`.
Text search parameters follow `GitLogProvider.kt` from the same reference.
Author filters follow `UserFilterPopupComponent.java`, `VcsLogUserResolver.kt`, `VcsUserUtil.java`, and `GitUserRegistry.java`.
Date filters follow `DateFilterPopupComponent.java`, `VcsLogDateFilterImpl.java`, and `DateFilterComponent.java`.
Path filters follow `StructureFilterPopupComponent.java`, `VcsStructureChooser.java`, and `SelectionManager.java` from the same reference.
The graph color implementation follows Rebased `DefaultColorGenerator.kt` and the Islands Dark theme values.
The graph sorter adapts `GraphLayoutBuilder.kt`, `BekBranchCreator.java`, `BekBranch.java`, `BekBranchMerger.java`, and `BekEdgeRestrictions.java`.
Copyright 2000-2024 JetBrains s.r.o. and contributors. These source files use the Apache 2.0 license.
Graph Options follows `VcsLogGraphOptionsChooserGroup.java` and `GraphOptionsUtil.kt` from the same reference.
Its icon comes from `platform/vcs-log/impl/resources/icons/new/intelliSort_dark.svg`.
The sorting fixtures follow `linearBek/BekTest.kt` and the original Java Bek classes at the pinned reference revision.
Filtered graph edges adapt `DottedFilterEdgesGenerator.kt`, `CollapsedGraph.java`, and `FirstParentController.kt` from the same reference.
The projection fixtures follow `DottedFilterEdgesGeneratorTest.kt` and `FirstParentTest.kt`.
Dashed strokes follow the dash and gap lengths in `SimpleGraphCellPainter.kt`.
Progress analysis follows `GitStandardProgressAnalyzer.java` from the same Rebased source.
Progress views follow `ProgressDialogUI.kt`, `ProgressUIUtil.kt`, and `InlineProgressIndicator.java`.
The indeterminate gradient and timing follow `DarculaProgressBarUI.java` and `expUI_dark.theme.json`.
Task modes for stashes follow `GitStashUtils.kt`. Full cancellation parity remains in progress.
The reference labels follow `GitRefManager.kt`, `SimpleRefGroup.kt`, `TagPainter.kt`, and `LabelIcon.java` from the same Rebased source.
The changes list follows `ChangesBrowserChangeNode.java`, `ChangesComparator.java`, `NaturalComparator.java`, and `ChangesTree.java` from that reference.
The Changes context menu follows `ChangesViewPopupMenu` in `VcsActions.xml` and the portable Rebased 1.1.24 menu.
The Copy popup follows `CopyReferencePopup.java`, `CopyPathProvider.kt`, `CopyPathsAction.java`, and `NonTrivialActionGroup.java`.
Paths from a Git root follow `CopyRepositoryRootPathProvider.kt` from the same reference.
Rollback follows `RollbackAction.java`, `RollbackChangesDialog.kt`, `RollbackWorker.java`, and `GitRollbackEnvironment.java` from the same reference.
The Push dialog follows `VcsPushDialog.java`, `PushLog.java`, `GitPushSupport.java`, `GitPushTarget.java`, and `GitOutgoingCommitsProvider.java`.
The Push toolbar includes additional icons from the same Rebased source.
The target editor follows `GitRefNameValidator.java` and `GitPushTargetPanel.java`.
The remote form follows `GitDefineRemoteDialog.kt` and the portable Rebased 1.1.24 behavior.
The Force Push confirmation follows `ForcePushAction.kt`, `GitSharedSettings.java`, and `PushSettings.java`.
Its warning icon comes from `platform/icons/src/expui/general/warningDialog_dark.svg` in the same reference.
The merge commit flow follows `GitCheckinEnvironment.kt`, `GitUnresolvedMergeCheckProvider.kt`, and `GitIndexInfoStagingAreaStateManager.kt`.
Rejected push recovery follows `GitPushOperation.java`, `GitPushNativeResultParser.java`, `GitRejectedPushUpdateDialog.kt`, and `GitStashChangesSaver.java`.
The rebase warnings follow `GitRebaseProcess.java`, `GitProtectedBranches.kt`, `GitRebaseOverMergeProblem.java`, and `GitCommitRequirements.kt`.
The Stashes view and restore options follow `GitStashUIHandler.kt`, `GitStashActions.kt`, `GitUnstashAsDialog.kt`, and `GitPreservingProcess.kt`.
The conflict workflow follows `GitMergeProvider.java`, `GitMergeUtil.java`, `MultipleFileMergeDialog.kt`, and `OneShotMergeFlowDelegate.kt`.
The merge window titles follow `MergeDialogCustomizer.kt` and the VcsBundle and DiffBundle resources in the same reference.
The repository menu follows `ProjectToolbarWidgetAction.kt`.
The branch menu follows `GitBranchesTreeModel.kt`, `GitBranchesTreeIconProvider.kt`, and the `GitBranchesPopup` classes.
Branch search follows `GitBranchesTreeModelUtil.kt`, `GitBranchesTreeSingleRepoModel.kt`, `GitBranchesTreeUtil.kt`, and `GitBranchesPopupHeaderActions.kt`.
Branch grouping and favorites follow `GitBranchesTreeModel.kt`, `GitBranchManager.kt`, `DvcsBranchManager.java`, and `DvcsBranchSettings.kt`.
The branch menu also uses CurrentBranchLabel, BranchLabel, Favorite, NotFavoriteOnHover, and Folder icons from that reference.
Branch expansion state follows `GitBranchesPopupTreeStateHolder.kt` and `GitDefaultBranchesPopup.kt`.
Recent branches follow `GitRecentCheckoutBranches.kt`, `GitBranchesCollection.java`, and `GitBranchOperation.java`.
Tag checkout follows `GitCheckoutAction.kt`. Detached tag names follow `GitRefUtil.java`.
The branch forms follow `GitNewBranchDialog.kt`.
Branch rename follows `GitRenameBranchAction.kt` and `GitRenameBranchOperation.java`.
Branch merge follows `GitMergeRefAction.kt`, `GitMergeOperation.java`, and `GitSmartOperationDialog.java`.
The completion of a resolved merge follows `GitMergeCommittingConflictResolver` from the same reference.
The selected branch push follows `GitPushBranchAction.kt`, `GitPushSource.java`, and `GitPushOperation.java`.
Project commit drafts follow `AbstractCommitMessagePolicy.kt` and `ChangesViewCommitMessagePolicy.kt`.
Shelf operations follow `ShelveChangesCommitExecutor.java`, `ShelveChangesManager.kt`, and `ShelvedChangesViewManager.java`.

The reference Rust TextMate grammar comes from Rebased 1.1.24.
Its upstream is `dustypomerleau/rust-syntax`, revision `268fd42cfd4aa96a6ed9024a2850d17d6cd2dc7b`.
Copyright (c) 2020 Dustin Pomerleau. The reference grammar uses the MIT license in `assets/licenses/RustSyntax-MIT.txt`.
The keyword color follows the Islands Dark scheme in the pinned Rebased reference.
JetBrains Mono Italic comes from that runtime and uses the existing JetBrains Mono OFL license.
Shelf labels and actions follow `VcsBundle.properties` and `VcsActions.xml` from the same reference.
The Shelf icons come from `platform/vcs-impl/resources/icons/Shelve_dark.svg` and `platform/icons/src/expui/vcs/unshelve_dark.svg`.
Stash creation and removal follow `GitStashDialog.kt`, `GitStashActions.kt`, and `GitStashOperations` in `GitStashUtils.kt`.
Its labels follow `GitBundle.properties` from the same reference.
Its icons come from `platform/vcs-impl/resources/icons/Stash_dark.svg` and `platform/icons/src/expui/general/questionDialog_dark.svg`.

Font license texts come from the [Inter repository](https://github.com/rsms/inter/blob/master/LICENSE.txt) and [JetBrains Mono repository](https://github.com/JetBrains/JetBrainsMono/blob/master/OFL.txt).

Undo grouping follows `DefaultRawTypedHandler.java`, `CommandMerger.java`, `BackspaceAction.java`, `DeleteAction.java`, and `TabAction.java` from the pinned Rebased reference.
These source files use the existing Apache 2.0 license.
The undo fixture records native Rebased 1.1.24 editor commands on temporary in-memory files.

Block indentation follows `IndentSelectionAction.java`, `UnindentSelectionAction.java`, and `EditorCoreUtil.java` from the same Apache-2.0 reference.
Change events remove matching prefix and suffix text, as specified by `OptimizedTextReplacement.java`.
The indentation fixture records native Rebased 1.1.24 text, caret, and selection states in focused temporary FileEditors.

Focused Undo and Redo follow `UndoRedo.java`, `Undo.java`, `Redo.java`, and `TextEditorCaretState.java` from the same Apache-2.0 reference.
The focused history fixtures record native Rebased 1.1.24 caret and selection restoration, including transparent caret movement.

Word navigation follows `EditorActionUtil.java`, `PlainTextSyntaxHighlighterFactory.java`, and `DeleteToWordBoundaryHandler.java` from the same Apache-2.0 reference.
Home, End, and vertical selection follow the editor action handlers and `CaretImpl.java` from that reference.
The character table records Java Character properties from the isolated Rebased 1.1.24 runtime.

Document saving follows `GeneralSettings.kt`, `SaveAndSyncHandlerImpl.kt`, `SaveAllAction.kt`, and `FileDocumentManagerImpl.java` from the same Apache-2.0 reference.
The save lifecycle fixture records native Rebased 1.1.24 memory, disk, dirty flags, and open files.

Closed document state follows `EditorHistoryManager.kt` and `FileDocumentManagerImpl.java` from the same reference.
The commit menu follows `intellij.platform.vcs.log.impl.xml` and `intellij.vcs.git.backend.xml` from that reference.

Markdown uses [pulldown-cmark 0.13.0](https://github.com/pulldown-cmark/pulldown-cmark) under the [MIT license](assets/licenses/pulldown-cmark-MIT.txt).

Tab menus follow `PlatformActions.xml`, `CloseAllEditorsAction.java`, and `PinActiveTabAction.java` from the Apache-2.0 reference.
Editor groups follow `SplitAction.java`, `EditorWindow.kt`, and `MoveEditorToOppositeTabGroupAction.kt` from that reference.
Editor drop zones and hints follow `TabsUtil.java`, `JBTabs.java`, and `DockableEditorTabbedContainer.kt` from that reference.
Tab insertion follows `SingleRowLayout.java`, `SingleRowLayoutStrategy.java`, and `TabLabel.kt` from that reference.
Detached editor layouts follow the per-window splitters in `DockWindow.kt` and `DockableEditorTabbedContainer.kt`.
Pinned tab order and scrolling follow `JBTabsImpl.kt`, `DockableEditorTabbedContainer.kt`, and `ScrollableSingleRowLayout.java`.
Editor tab appearance settings follow `EditorTabsConfigurable.kt` and `EditorTabsOptionsModel.kt`.
Pinned rows follow `ScrollableMultiRowLayout.kt` and `MultiRowLayout.kt`.
Pinned tab compression follows `CompressibleTabsRow.kt`.
Tab selection on close follows `EditorWindow.kt`.
The tab limit and closing order follow `EditorTabsConfigurable.kt` and `EditorWindow.kt`.
Detached editors follow `EditSourceInNewWindowAction.java` and the editor docking code from that reference.
Session restore follows the lazy tab loading in `EditorsSplitters.kt` from that reference.
Directory grouping follows `SelectChangesGroupingActionGroup` from that reference.
The group and pin icons come from `platform/icons/src/actions/groupBy_dark.svg` and `platform/icons/src/actions/pinTab.svg` in that reference.
These icons use the [Apache 2.0 license](assets/licenses/Apache-2.0.txt).
