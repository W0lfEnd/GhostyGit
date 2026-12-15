# Opening the Git log on Windows

[Back to GhostyGit](../../README.md) · [Raw measurements](samples.csv) · [Test harness](../../scripts/measure-clients.ps1)

This comparison asks how long it takes for the first page of commits to appear, and how much memory the main application process holds with that page open. It covers one machine and two generated repositories. A project with a large working tree, many refs, or expensive hooks may behave differently.

## Test setup

| Component | Tested configuration |
| --- | --- |
| Machine | AMD Ryzen 7 5700X3D, 8 cores, 16 threads, 64 GiB RAM |
| OS | Windows 11 Pro x64, build 26300, 100% scaling |
| Tools | Git for Windows 2.55.0, PowerShell 7.7.0 |
| GhostyGit | 0.1.0, release profile, Rust 1.100.0, x86_64-pc-windows-msvc, default features |
| Rebased | 1.1.24, build 263.7307.SNAPSHOT, bundled JetBrains Runtime 25.0.4.1, default VM options |
| Small repository | [24 commits](../../scripts/create-fixture.py), one merge, two modified files and two untracked files |
| Long history | [100,000 commits](../../scripts/create-history-fixture.py) changing one tracked text file on a single branch |

Both clients opened the same local directory for each test, one at a time. The harness checked the HEAD object ID and Git status after every run. It ignored Rebased's local `.idea` metadata. Neither repository had an external remote. The long-history case exercises history length with a tiny checkout. It does not simulate a 100,000-file project.

## Results by launch

| Commits | Client | Run | Open (s) | Private RAM (MiB) | Total RAM (MiB) | Peak (MiB) | CPU (ms/s) |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 24 | GhostyGit | 1 | 1.875 | 30.3 | 83.5 | 83.7 | 6.1 |
| 24 | GhostyGit | 2 | 1.097 | 30.0 | 83.3 | 83.5 | 3.1 |
| 24 | GhostyGit | 3 | 1.189 | 30.7 | 84.0 | 84.2 | 12.2 |
| 24 | Rebased | 1 | 4.891 | 642.2 | 886.2 | 887.5 | 18.1 |
| 24 | Rebased | 2 | 4.035 | 573.0 | 791.8 | 795.0 | 6.1 |
| 24 | Rebased | 3 | 3.916 | 609.3 | 815.0 | 829.0 | 21.5 |
| 100,000 | GhostyGit | 1 | 1.601 | 29.7 | 83.1 | 83.2 | 0.0 |
| 100,000 | GhostyGit | 2 | 1.561 | 30.2 | 83.6 | 83.7 | 0.0 |
| 100,000 | GhostyGit | 3 | 1.482 | 30.6 | 84.0 | 84.1 | 3.0 |
| 100,000 | Rebased | 1 | 4.945 | 680.4 | 924.5 | 934.6 | 9.2 |
| 100,000 | Rebased | 2 | 4.373 | 628.8 | 848.1 | 860.7 | 3.0 |
| 100,000 | Rebased | 3 | 4.723 | 639.5 | 845.8 | 856.7 | 6.1 |

### How to read the numbers

- **Open** starts immediately before process creation. A Windows capture loop checks the log area for at least six visible rows of text, sleeping 50 ms between checks. It stops on the first matching frame. The timings include capture overhead. They do not measure full indexing, completion of background tasks, or the first user interaction.
- **Private RAM** is the Windows private working set. These resident pages belong exclusively to the application. **Total RAM** is the full process working set, including shared pages. **Peak** is the highest total working set Windows recorded from launch through the last sample. All three are in MiB (1,048,576 bytes). The CSV's `private_bytes` field measures committed virtual memory separately.
- **CPU** is process CPU time consumed between the first and last samples, expressed in milliseconds per second of wall time. A fully busy logical core would use 1,000 ms/s. Short sampling windows and timer resolution make small differences noisy.
- Only the main GUI process is counted. Git subprocesses, other helper processes, GPU memory and the system file cache are outside the measurement. Both clients keep their own default panes and background services.
- Each client starts with a new settings directory per repository and reuses it for trials 2 and 3. Trial 1 is a fresh profile, with no attempt to flush the Windows disk cache. Client order alternates between trials and is reversed between repositories.
- After the log appears, the harness waits 15 seconds without interaction. It records six samples roughly one second apart. Each row above shows the median of the six memory samples, the final peak, and CPU time over the sampling interval. The main README uses the median of the three per-run values. The CSV stores byte counts, elapsed milliseconds and cumulative CPU microseconds.

## Repeat the comparison

Use Windows x64 with PowerShell 7, Git, Python 3, a 100% display scale, and a display large enough for a 1583 × 919 window. The scripts use an isolated Windows desktop. They capture log frames to verify the timing and use the included Java probe to close the test instance of Rebased after sampling.

1. Build GhostyGit with the [release instructions](../../README.md#build-from-source), or point `GHOSTYGIT_EXE` to the extracted executable.
2. Obtain the [Rebased 1.1.24 Windows x64 distribution](https://github.com/DetachHead/rebased/releases) and place its runtime under `.references/runtime/rebased-1.1.24`. Check that `bin/rebased64.exe` and `jbr/bin/javac.exe` exist there.
3. From the GhostyGit repository root, run the following command.

```powershell
.\scripts\measure-clients.ps1
```

The first line of `artifacts/measure-clients.log` gives the output directory. Check the ready and idle PNGs for populated history rows before using `samples.csv`. Timing detection depends on the dark theme, desktop layout and scale. A different layout can invalidate a run.

The measured GhostyGit executable has SHA-256 `7bdb7a60ec13aade4e41b9328f7b79f5c57b555b9a761fd428b16f66f9e535ee`.
