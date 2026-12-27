# Measuring lq and LyX Preview

Run these checks from the directory containing `Cargo.toml`. Use release builds and matching compiled extension directories. Keep both revisions on the same machine with the same LyX layouts, fonts and fixture tree. The generated documents and edits live in private working directories. The measurements exclude the time needed to prepare inputs.

## Windows comparison

The [full table](benchmarks/windows.csv) compares `4fa93c9` and `43c58a4` on Windows 11 x64 with Rust 1.98.0 (MSVC), PowerShell 7.7 and Node 24.18.0. Each CLI result is the median of six fresh processes per build after one warm-up. Both builds used the same generated inputs and the same copies of the manuals. The first 135 cases used fallback layouts. The other 18 ran with the LyX 2.5.1 resources available.

On the 135 default workloads, the median of the individual speedups was **5.04×**. The median ratio of old to new peak working set was **6.32×**. Of these workloads, 43 ran at least 10× faster and 42 used at most a tenth of the previous peak memory.

Adding one median run per workload gives **38.03 s before and 3.31 s after** (11.47×). That sum gives expensive jobs more weight. It excludes the 18 additional cases and all opt-in stress tests. Two earlier runs during development had median speedups of 4.89× and 5.03×. Very small differences can reverse across runs. For example, the one-file edit with 1,000 unrelated undo files stayed within 0.1 MiB of its old peak in the last two runs.

| Workload | Layouts | Before (ms) | After (ms) | Speedup | Before (MiB) | After (MiB) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Preview 16 levels of nested list breaks | Fallback | 1754.57 | 13.85 | 126.68× | 7.22 | 5.93 |
| Find the last table among 2,000 by its paragraph | Fallback | 2138.85 | 25.23 | 84.77× | 73.32 | 13.26 |
| Insert after 3,000 paragraphs | Fallback | 1274.46 | 22.22 | 57.36× | 36.93 | 8.05 |
| Count matches inside footnotes | Fallback | 438.40 | 18.68 | 23.47× | 255.65 | 5.42 |
| Edit the last of 40,000 tracked runs | Fallback | 697.74 | 45.30 | 15.40× | 382.15 | 17.70 |
| Replace across 20,000 paragraphs with tracking | Fallback | 248.70 | 68.77 | 3.62× | 124.50 | 24.40 |
| Read a cached 96 MiB graphic | Fallback | 77.45 | 67.17 | 1.15× | 101.36 | 5.99 |
| Regex phrase search, 6 MiB | Fallback | 16.33 | 15.09 | 1.08× | 23.39 | 11.46 |
| User Guide, positional selector | LyX | 1677.03 | 16.85 | 99.53× | 55.63 | 8.74 |
| User Guide, full preview | LyX | 163.84 | 58.17 | 2.82× | 43.11 | 15.73 |
| Math manual, full preview | LyX | 106.64 | 44.65 | 2.39× | 31.47 | 12.33 |
| Preview 20,000 paragraphs for the extension | LyX | 103.31 | 30.50 | 3.39× | 60.58 | 11.89 |
| Render one citation with 500 keys | LyX | 742.71 | 18.06 | 41.12× | 6.29 | 5.96 |

The positional selector is `layout ~ layout:nth-match(5)`. The nested list case used to repeat work at each list boundary. The regex and graphic cases illustrate operations where much of the time still goes to process startup or reading the input. The measurements include the CLI process only.


### Extension

For the extension measurements, each build used its matching CLI. The timing scripts run the compiled adapter and jsdom with a mock editor. These numbers exclude Electron IPC, browser layout, painting and VS Code itself. The full-page tests use five warmed trials and include starting lq. The retained sizes for the host and the page measure different stages.

| Test | Before | After |
| --- | ---: | ---: |
| Read and parse a 20,000-paragraph preview | 112.58 ms | 26.71 ms |
| Response size for that document | 5,252,922 B | 1,844,024 B |
| Host memory retained for 80 includes | 14.86 MiB | 1.33 MiB |
| Parse the User Guide and locate headings and targets | 18.44 ms | 3.09 ms |
| Show the top-level groups for 20,000 changes and 1,000 headings | 13.95 ms | 0.44 ms |
| Heap for those groups, excluding the shared response | 14.26 MiB | 0.32 MiB |
| Fully expand the same groups | 18.58 ms | 15.93 ms |
| Load an 8,000-change page through script startup | 579.85 ms | 209.77 ms |
| Heap for that page in a fresh jsdom process | 164.83 MiB | 120.89 MiB |
| Toggle one of 40 reviewers | 84.15 ms | 3.92 ms |
| Read a selection across 1,500 formatting runs | 225.49 ms | 6.92 ms |
| Refresh 24 cached drawings on a filesystem supporting hard links | 101.8 ms | 22.0 ms |

A generated document with 160,000 short Standard paragraphs and source lines reached the old adapter's 16 MiB output limit. The new adapter received all 160,000 owners in 15,310,705 bytes. Both builds enforced the same limit. This test stops before creating a webview.

### Updating an open page

These are two paths in the **new** extension. Both run the same warm CLI with LyX 2.5.1 resources. Each pair compares replacing the whole page and applying an incremental update. Times include the CLI, decoding and the jsdom update. Page bytes measure what the host sends to one pane. They exclude the CLI response. The harness alternates the order, discards the warm-up pair and reports the median of seven runs per path.

| Edit | Full (ms) | Update (ms) | Speedup | Full page (B) | Update (B) |
| --- | ---: | ---: | ---: | ---: | ---: |
| User Guide, text inside a list | 552.99 | 44.59 | 12.40× | 2,780,359 | 7,255 |
| Styled text with a graphic, 5,000 paragraphs | 104.51 | 8.28 | 12.62× | 522,858 | 436 |
| Accept or restore one replacement, 5,000 paragraphs under review | 159.32 | 34.25 | 4.65× | 885,294 | 568 |
| Restyle a filtered change, 5,000 paragraphs | 206.75 | 13.59 | 15.21× | 885,213 | 504 |
| Split or join in a review, 5,000 paragraphs and a graphic | 164.86 | 44.62 | 3.69× | 885,509 | 1,000 |
| Split or join, 20,000 paragraphs and a graphic | 321.80 | 76.19 | 4.22× | 1,882,930 | 900 |

An edit that shifts many IDs still updates the affected anchors. Unsupported changes, an unexpected page state or a missing acknowledgement trigger a full repaint. Opening a document leaves no idle CLI process. After a save, one process can stay available for 1.5 seconds. In the test runs it retained about 6 to 10 MiB of working set between quick saves.

### Packages

| Windows x64 artifact | Before (B) | After (B) | Reduction |
| --- | ---: | ---: | ---: |
| Standalone release executable | 5,057,536 | 4,137,984 | 18.2% |
| CLI transfer for managed Preview installs | 5,057,536 | 1,455,547 | 71.2% |
| VSIX | 76,825 | 66,265 | 13.7% |
| Extracted VSIX contents | 200,339 | 153,609 | 23.3% |

The package check used a clean archive of `f042f1a` and Node 22.24.0. The extension contains 11 files, down from 28. The managed size comes from staging the new release locally with `tools/prepare-release.cjs`. A release must include the Brotli archive and checksums for this transfer size to apply. The installer can still use a standalone executable. It verifies the download and the unpacked file. Only one CLI copy is needed on disk after installation.

## Reproducing the measurements

### CLI

Build with `cargo build --locked --release`. To compare revisions, save the first build as `target/measure/before.exe` before rebuilding. Create the directory if needed. In PowerShell 7 on Windows run

```powershell
./tools/measure.ps1 -Binary target/measure/before.exe,target/release/lq.exe -Samples 6 |
    Export-Csv -LiteralPath target/measure/results.csv
```

Use `-Filter 'guide|12k styled|3k insert'` for a subset. For a single build, omit `-Binary`. Each case warms each binary once. The first binary rotates on each round. A multiple of the number of builds balances the starting order. Each build has its own cache, undo directory and local config with refresh disabled. Every measured process must exit successfully.

- `MS` is the median process lifetime, including startup and writing stdout. The harness drains output into a null stream.
- `PeakMiB` is the median of the CLI process peaks sampled with `PeakWorkingSet64`. Sampling can miss the end of very short processes. It excludes subprocesses such as ImageMagick.
- `Bytes` is the executable length. Compare downloaded bytes and installed sizes separately.
- A name ending in `pipe` requests the extension's private asset directory and compact response. The harness still starts a fresh process for each run.

Use `-InstalledLyX` to add toolbar and citation workloads on a machine with discoverable LyX resources. Discovery runs for the manual fixtures with either setting. Check which installation and user layouts are available before comparing builds.

Use `-KeepInputs` to inspect the generated files. The following groups are opt-in because earlier builds can require excessive memory, overflow their stack or fail to finish.

| Switch | Workloads |
| --- | --- |
| `-LargeReads` | 64 MiB books and a million source nodes, sparse and dense output |
| `-LargeEdits` | Edits, snapshots and undo on those large inputs |
| `-LargeReports` | Deep or wide outlines, long references and adjacent changes |
| `-DeepPreview` | Nested boxes, undo and long math scripts |
| `-LongRanges` | Overlapping paths through 6,000 siblings, up to nearly 36 billion ordered matches |

### Extension and packaging

Use Node 22 or later with the extension development dependencies installed. Compile before running the measurements. Packaging replaces `out/extension.js` with the bundled entry point. Run `npm run compile` again before testing individual modules.

```powershell
Push-Location lyx_preview
npm ci
npm run compile
Pop-Location
node tools/check-preview.cjs target/release/lq.exe
node --expose-gc tools/measure-tokens.cjs lyx_preview/out=target/release/lq.exe
node --expose-gc tools/measure-tokens.cjs --paragraphs=160000 lyx_preview/out=target/release/lq.exe
node tools/measure-outline.cjs lyx_preview/out=target/release/lq.exe
node --expose-gc tools/measure-tree.cjs lyx_preview/out
node --expose-gc tools/measure-webview.cjs lyx_preview/out=target/release/lq.exe
node tools/measure-update.cjs lyx_preview/out
node tools/measure-rasters.cjs target/release/lq.exe
node tools/measure-reload.cjs target/release/lq.exe lyx_preview/out
node --expose-gc tools/measure-save.cjs target/release/lq.exe --burst --guide
node --expose-gc tools/measure-save.cjs target/release/lq.exe --burst --pending --review
```

For side-by-side runs, pass the two compiled directories in order. The outline, webview and token scripts accept pairs such as `old/out=target/measure/before.exe`. The raster script takes one or more CLI paths. The reload script needs compiled versions with the shared `PreviewDocument` class.

- `check-preview` checks every fixture in `tests/fixtures`. It expands the indexed owners and changes, checks navigation targets and compares the compact and streamed articles, including cold and reused icons.
- `measure-tokens` counts bytes on the pipe and times the process and the host's parser together. Retained memory is the change in Node heap and array buffers after garbage collection. With `--paragraphs=N`, the script runs just that size and reports `OUTPUT_LIMIT` if the extension stops the render. Repeat the option to try several sizes.
- `measure-outline` times matching rows to lines. `measure-tree` measures the provider with a mock VS Code API. `measure-webview` breaks down the host, jsdom parsing and script startup. Its combined time includes the CLI when given a binary. Page heap is the median of three fresh Node processes, each with one page through script startup. Startup and interaction times use five trials after a warm-up. Use a directory alone to exercise a hand-built page.
- `measure-save` alternates a full replacement and an update of the same webview. Both use the current adapter, the same CLI and jsdom. `--burst` enables reuse of the preview process. `--styled`, `--graphic`, `--split` and `--paragraphs=20000` change the synthetic input. `--pending --restyle --filtered` edits one of many changes with author filtering enabled.
- `measure-reload` times clean editor notifications after an external write, up to the point where a render is available to the panels. The harness writes real files and simulates the editor events. `measure-update` uses a generated local download in a fresh process. `measure-rasters` checks actual file reuse on your filesystem against a seeded image cache.

To test an unpacked production build through a mock VS Code host, package it and pass the resulting archive to `check-package`. Use `--managed` to build and install a compressed release locally in a temporary directory. For an older CLI, `--legacy` skips checks for newer protocols. No release is uploaded.

```powershell
Push-Location lyx_preview
npm run package -- --out ../target/measure/preview.vsix
Pop-Location
node tools/check-package.cjs target/measure/preview.vsix target/release/lq.exe
node tools/check-package.cjs target/measure/preview.vsix target/release/lq.exe --managed
```
