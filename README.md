<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/icon.svg">
    <source media="(prefers-color-scheme: light)" srcset="brand/icon-light.svg">
    <img src="brand/icon-light.svg" alt="lq logo" width="80" height="80">
  </picture>
</p>

`lq` is a standalone CLI designed to parse, query, and mutate LyX documents (`.lyx` files).

## Quick start

- Build with Rust 1.98 using `cargo build --release`, or download the binary for your system from [Releases](https://github.com/naivej/lq/releases). Choose the file without the `.br` suffix for a manual install.
- Run `lq init` to create a local configuration in `.lq/`
- Run `npx skills add naivej/lq` to install the skill
- (Optionally) Install the [LyX Preview extension for VS Code](lyx_preview/README.md) and let it download/update `lq`.
- Ask your agent to `/use-lq`
- Explore `lq help` to learn more

## Highlights

- `lq` mutates `.lyx` files in the same way as LyX (verified against the LyX source code).
- CLI and skill designed for AI agents.
  - The skill also covers how to use headless LyX to create, import, and export LyX documents, allowing users to work with LaTeX (and other supported formats) using LyX as a translator.
- Review tracked changes in LyX with automatic refresh through [LyXServer](https://wiki.lyx.org/LyX/LyXServer), or in VS Code with [LyX Preview](lyx_preview/README.md).

## Compatibility

- Developed and verified against **LyX 2.4 and LyX 2.5**.
- Tested platform: GitHub Actions (`ubuntu-latest`, `windows-latest`, `macos-latest`), and the author's Windows 11.

### Windows patch

LyX's Windows LyXServer has a response-delivery race that can lose a command's *response* even though the command executed. This is an upstream LyX bug that affects `lq` auto-refresh.  
While the upstream fix is pending, a patched LyX build is provided in [`lyx_patch/`](lyx_patch/) with one-click swap scripts for reliable response confirmations and fast refresh.  
Without the patch, `lq` works around the race: a command counts as dispatched once written to the pipe, so warnings mean "unconfirmed", not "failed" — the command was almost certainly executed.

## Development

- [Regression properties and how to run them](tests/REGRESSIONS.md)
- [Performance measurements, workloads and package checks](tools/README.md)

## License

MIT
