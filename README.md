<div align="center">
  <img src="assets/icons/wispgit-ghost.svg" alt="" width="84" height="84">
  <h1>GhostyGit</h1>
  <p><strong>A small Git client for Windows, optimized for fast startup and low RAM usage.</strong></p>
  <p>An independent rewrite of <a href="https://github.com/DetachHead/rebased">Rebased</a> in Rust and GPUI.</p>
  <p><strong>8.6 MiB download</strong> · <strong>30.2 MiB private RAM</strong> · <strong>1.56 s to open the log</strong><br>
  <a href="#performance">Windows x64 release and benchmark on a 100,000-commit repository</a></p>
  <p>
    <a href="https://github.com/W0lfEnd/GhostyGit/releases/download/v0.1.0/GhostyGit-v0.1.0-windows-x64.zip"><img alt="Download GhostyGit 0.1.0 for Windows x64" src="https://img.shields.io/badge/Download_Windows_x64-v0.1.0-167D87?style=for-the-badge"></a>
  </p>
  <p><a href="#performance">Performance</a> · <a href="#quick-start">Quick start</a> · <a href="#walkthrough">Walkthrough</a> · <a href="#build-from-source">Build from source</a></p>
</div>

![GhostyGit on a sample photo library, showing local changes, a branching commit graph and the files in the selected commit](docs/media/history.png)

## Performance

On a local repository with **100,000 commits**, GhostyGit showed the log in **1.56 seconds** and used **30.2 MiB of private RAM** after opening. On the same checkout, Rebased 1.1.24 took 4.72 seconds and used 639.5 MiB.

![Private RAM and launch time for GhostyGit and Rebased on two local Git repositories](docs/media/performance.svg)

| Commits | Client | Open time | Private RAM | Total working set | Peak working set |
| ---: | --- | ---: | ---: | ---: | ---: |
| 24 | GhostyGit | 1.19 s | 30.3 MiB | 83.5 MiB | 83.7 MiB |
| 24 | Rebased | 4.04 s | 609.3 MiB | 815.0 MiB | 829.0 MiB |
| 100,000 | GhostyGit | 1.56 s | 30.2 MiB | 83.6 MiB | 83.7 MiB |
| 100,000 | Rebased | 4.72 s | 639.5 MiB | 848.1 MiB | 860.7 MiB |

The numbers are medians from three launches per client and repository on one Windows 11 PC. **Private RAM** counts physical memory exclusive to the main process. **Open time** ends when the commit list appears. Both examples use generated repositories with small working trees. Results will vary with hardware, background activity, and repository contents.

[Read the method and per-run results](docs/benchmarks/README.md) · [Download raw samples](docs/benchmarks/samples.csv) · [Run the benchmark](scripts/measure-clients.ps1)

### How GhostyGit keeps memory usage low

The log loads commits in pages. Its [in-memory cache](src/history.rs) holds up to eight pages with a 4 MiB target, and can keep one larger page on its own. Older pages move to temporary storage. [Graph sorting](src/log_order.rs) can reuse a memory-mapped index across filters. The cache budget covers history pages only. Sorting a full graph still needs temporary memory proportional to its size.

## Quick start

1. Install [Git for Windows](https://git-scm.com/downloads/win) and check that `git --version` works in PowerShell.
2. [Download the Windows x64 ZIP](https://github.com/W0lfEnd/GhostyGit/releases/download/v0.1.0/GhostyGit-v0.1.0-windows-x64.zip) and extract it. A [SHA-256 checksum](https://github.com/W0lfEnd/GhostyGit/releases/download/v0.1.0/SHA256SUMS.txt) is available for verification.
3. Run `ghostygit.exe` and press <kbd>Ctrl</kbd> + <kbd>O</kbd> to open a repository. You can also clone one from the welcome screen.

To open a specific repository from PowerShell, pass its path as the first argument.

```powershell
.\ghostygit.exe "C:\Projects\my-repo"
```

GhostyGit uses your system Git configuration and credential helper. The Windows build is unsigned. This is an early release, so try history edits and conflict resolution on a disposable clone first.

## Walkthrough

### Find the change that introduced a bug

Type a word or hash in **Log**. Narrow the results by branch, author, date, or path. Select a commit to see the files it touched. Select several commits to review their combined changes.

![Filtering the log for cache and selecting matching commits to inspect changed files](docs/media/filter.gif)

### Review a diff and commit only the files you want

In **Changes**, select a file and press <kbd>Enter</kbd> to compare both versions. Use <kbd>Space</kbd> to toggle inclusion. GhostyGit keeps unrelated staged changes intact and saves a separate commit draft for each repository.

![Opening a side-by-side diff, excluding two files and drafting a commit message](docs/media/review.gif)

<details>
<summary>View the side-by-side diff at full size</summary>

![A Rust file before and after a change to preview sizing, with inline additions and deletions](docs/media/diff.png)

</details>

### Work across branches

- Compare a branch or tag with your working tree, swap sides, and bring back selected files.
- Shelve part of your work or use Git stashes. Preview saved changes before applying them.
- Update a tracked branch by merge or rebase. Resolve text conflicts in a three-pane editor.
- Preview outgoing commits, choose the target branch, and push without leaving the client.

| Shortcut | Action |
| --- | --- |
| Ctrl + O | Open a repository |
| Ctrl + D | Show the selected file diff in Changes |
| Ctrl + S | Save all edited files |
| Ctrl + T | Update Project |
| Ctrl + Shift + K | Preview outgoing commits and push |

## Build from source

Use stable Rust with the Windows MSVC toolchain, Git, Visual Studio C++ Build Tools, and a Windows SDK containing the x64 HLSL compiler (`fxc.exe`). The PowerShell wrapper locates the SDK for GPUI.

```powershell
git clone https://github.com/W0lfEnd/GhostyGit.git
cd GhostyGit
.\scripts\cargo.ps1 -CargoArguments @('build', '--release', '--locked', '--bin', 'ghostygit')
.\target\release\ghostygit.exe
```

Run the core tests with `cargo test --locked --no-default-features`. The [development guide](docs/DEVELOPMENT.md) covers UI tests and local Git workflows.

## Credits

GhostyGit brings the workflow of [Rebased by DetachHead](https://github.com/DetachHead/rebased) to a native Rust application. It is an independent project with no affiliation with DetachHead or JetBrains. Feature coverage is still evolving.

The interface uses [GPUI](https://www.gpui.rs/), Inter, JetBrains Mono, and selected IntelliJ Platform icons and algorithms. See the [upstream attribution](NOTICE.txt) and [third-party notices](THIRD_PARTY_NOTICES.md) for sources, modifications, and license terms.
