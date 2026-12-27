<div align="center">

<a href="https://amazingboom.app/inlay/?lang=en">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/icon-dark-256.png">
    <source media="(prefers-color-scheme: light)" srcset="assets/readme/icon-light-256.png">
    <img src="assets/readme/icon-light-256.png" alt="Inlay" width="88" height="88">
  </picture>
</a>

# Inlay

**Code and writing, set in ink on one sheet.**

A cross-platform native desktop workspace built in Rust with `cpui-render`, free of browser runtimes.<br>
Designed for daily programming, technical writing, multi-format document reading, and remote SSH work.

<p>
  <a href="https://github.com/boomytc/Inlay/releases"><img src="https://img.shields.io/github/v/release/boomytc/Inlay?style=flat-square&color=a4372b&label=Release&labelColor=241d17" alt="Latest Release"></a>
  <a href="https://github.com/boomytc/Inlay/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/boomytc/Inlay/ci.yml?branch=main&style=flat-square&label=CI&labelColor=241d17" alt="CI Status"></a>
  <img src="https://img.shields.io/badge/macOS%20%7C%20Windows%20%7C%20Linux-595046?style=flat-square&label=Platforms&labelColor=241d17" alt="Platforms">
  <a href="LICENSE"><img src="https://img.shields.io/badge/GPL--3.0--or--later-595046?style=flat-square&label=License&labelColor=241d17" alt="GPL-3.0-or-later"></a>
</p>

<p>
  <a href="https://amazingboom.app/inlay/?lang=en">Website</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#why-inlay">Why Inlay</a> ·
  <a href="#features">Features</a> ·
  <a href="#download">Download</a> ·
  <a href="https://amazingboom.app/inlay/?lang=en#changelog">Release Notes</a> ·
  <a href="https://github.com/boomytc/Inlay/issues">Issues</a> ·
  <a href="README.md">简体中文</a>
</p>

</div>

---

## Screenshots

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/readme/shot-markdown-dark.webp">
    <source media="(prefers-color-scheme: light)" srcset="assets/readme/shot-markdown-light.webp">
    <img src="assets/readme/shot-markdown-light.webp" alt="Inlay native Markdown and TeX math preview" width="100%">
  </picture>
</p>

<table>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/readme/shot-diff-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="assets/readme/shot-diff-light.webp">
        <img src="assets/readme/shot-diff-light.webp" alt="Inlay curved side-by-side Git diff">
      </picture>
      <br>
      <sub>Curved side-by-side diff with per-hunk staging checkboxes</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/readme/shot-terminal-dark.webp">
        <source media="(prefers-color-scheme: light)" srcset="assets/readme/shot-terminal-light.webp">
        <img src="assets/readme/shot-terminal-light.webp" alt="Inlay integrated terminal with command blocks">
      </picture>
      <br>
      <sub>Integrated PTY terminal (inlay-pty) with collapsible command blocks</sub>
    </td>
  </tr>
</table>

---

## Why Inlay

- **Fast and native, with no browser runtime**: Built end-to-end in Rust from the text buffer (`ropey`), syntax lexing, and TeX/Markdown typesetting to the `cpui-render` drawing engine. No Electron or WebView memory overhead, compact ~20 MB installers, and immediate startup and scrolling on large files.
- **One workspace for code, technical writing, and reading**: Stop jumping between an IDE, a Markdown editor, and document viewers. Write code with LSP and curved diffs, typeset formulas and LaTeX, and open PDF, EPUB, DOCX, XLSX/CSV, and media natively in the same window.
- **Modular by design**: Keep the full developer toolset on hand when coding, or disable Git, terminal, SSH remote, and language servers in settings whenever you want a focused writing sheet with minimal background overhead.
- **Easy migration and calm readability**: Import existing VS Code color themes and keymaps out of the box, or switch across 16 calibrated Xuan Paper and Nightfall themes with bilingual EN / 中文 UI.
- **Open source and cryptographically signed**: Released under `GPL-3.0-or-later` with Ed25519-signed installers and update manifests, no cloud lock-in.

---

## Features

<table>
  <tr>
    <td width="50%" valign="top">
      <strong>Native Editing &amp; Language Intelligence</strong><br><br>
      Driven by a Rust text engine and <code>cpui-render</code> with Vim mode, multi-cursor, regex find/replace, and outline navigation. Connects to local LSP servers for diagnostics, completion, go-to-definition, rename, format-on-save, and inlay hints, plus VS Code theme and keymap import.
    </td>
    <td width="50%" valign="top">
      <strong>Live Markdown &amp; Multi-Format Reading</strong><br><br>
      Split real-time Markdown preview with TeX math formulas, Mermaid diagrams, slash (<code>/</code>) commands, typewriter focus mode, and LaTeX compilation. Opens PDF, EPUB, DOCX, XLSX/CSV, SVG, and images in native tabs. Media files open in external applications.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <strong>Integrated Git &amp; Command-Block Terminal</strong><br><br>
      Includes staging views, branches and worktrees, stash management, inline blame, and split/inline diffs. Built-in PTY terminal (<code>inlay-pty</code>) supports bottom/right docking, command-block timing and folding, Windows ConPTY / WSL folders, and Python environment detection.
    </td>
    <td width="50%" valign="top">
      <strong>Remote SSH &amp; Modular Workspace</strong><br><br>
      Connect to remote hosts over SSH via a lightweight remote binary (<code>inlay-server</code>). Disable Git, terminal, remote, or LSP modules anytime for a distraction-free writing sheet. Ships with 16 calibrated Xuan Paper &amp; Nightfall themes and bilingual EN / 中文 UI.
    </td>
  </tr>
</table>

---

### Notebooks and local extensions

Opening an `.ipynb` file shows a read-only preview by default. Choose JSON in the tab bar to edit the same buffer. Returning to preview uses unsaved changes. Inlay remembers your preferred view. Reading only uses embedded content and requires no Python installation. To run code, save the changes you want to share and open the file in its default application.

In Settings → Modules → Extensions, select the local folder containing `manifest.json`. Review contributions and conflicts before enabling the extension. Themes, file icons, syntax rules and keymaps work offline. See [the specification and four installable examples](extensions/README.md) and [the module development guide](docs/modules.md).

### Navigate a project and investigate problems

Type `#` in Quick Open to find symbols across the workspace. Try `#compare git` to narrow a name by path or container. Use the arrow keys to preview the declaration, Enter to jump, and Esc to cancel. Use `@` for the current file. The index follows the file list and outline rules, preferring unsaved text. It includes up to 200,000 symbols from UTF-8 files of at most 1 MiB each and shows the top 200 matches.

Right-click in the editor and choose **Code Navigation** to peek at definitions and references. With a compatible language server you can also jump to implementations or type definitions and explore callers, callees, supertypes and subtypes one level at a time.

Run **Show Problems** to see diagnostics from language servers, terminal commands, Markdown link checks and LaTeX builds. Filter by path, keyword, severity or source. The arrows navigate across files. Rerunning a task in the same folder replaces its results. Terminal diagnostics require command blocks and recognizable locations. Inlay inspects up to 20,000 lines and 2 MiB of output per command.

### Project settings, tasks and tests

A local `.inlay-project` can define `"settings": {"files": {"insertFinalNewline": true}, "format": {"onSave": false}}` alongside `folders`. Switches and language commands in the file’s own folder (`.inlay/config.json`) take precedence over project settings, followed by user settings. Exclusions accumulate. Save cleanup still respects EditorConfig. Settings shows the source of project overrides for save options.

Enable Terminal and run **Show Test Explorer**. The gutter triangle runs one test. You can also run a file, a module, a filtered list or just the failed cases. Save the test files and confirm the selection to run. Local discovery reads source files and follows standard Cargo layouts, Go test functions and pytest conventions. Use a project command for generated tests or custom layouts.

The terminal run menu works in local and SSH projects. Save this example as `.inlay/run.json` and choose `verify`. It checks formatting, runs lint and unit tests in parallel, then builds. A failure stops the other tasks in that stage and cancels later stages. Steps refer to ordinary commands in the same file. Review the host, directory and command for every SSH run. Start the task again manually after a disconnect.

```json
{
  "configurations": [
    {"name": "verify", "steps": ["format", ["lint", "unit"], "build"]},
    {"name": "format", "command": "cargo fmt --all --check"},
    {"name": "lint", "command": "cargo clippy", "args": ["--workspace"]},
    {"name": "unit", "command": "cargo test", "env": {"RUST_BACKTRACE": "1"}},
    {"name": "build", "command": "cargo build", "cwd": "."}
  ]
}
```

Test Explorer keeps previous results and marks them outdated when source files or common build configuration files change in the same workspace folder. **Rerun Last Test Selection** repeats the last confirmed set regardless of the current filter. Commit warnings flag outdated, running or failing tests. For folders where you ran tests, they also flag partially staged source changes and source files rewritten by pre-commit tools in Inlay. Inlay tracks filesystem notifications, saves and unsaved edits in this window. These indicators cannot certify the whole project or the staged snapshot.

Choose **Copy Failure Report…** to preview or copy Markdown for a recent failure. Reports include the directory, command, exit code, diagnostic locations and a bounded log excerpt. They omit environment settings. Check commands and output for sensitive information before sharing.

### Development services and worktree setup

**Show Services and Ports** lists loopback addresses seen in local and SSH terminals. Forward an SSH port, copy an address, jump to a terminal or restart a managed service. The list keeps the scheme, loopback host and port and drops paths and query strings. An address in terminal output does not guarantee the service is still running. When creating a worktree, select which `git.worktreeCopy` rules to use for ignored files. Check for secrets and local configuration first. In the new worktree, **Set Up Worktree Environment** lets you select initialization and startup tasks and confirm the commands.

The following `.inlay/run.json` starts two services in parallel. It waits for TCP connections on both loopback ports before running the integration tests. A listening socket alone does not guarantee application health. An occupied port, failure or timeout cancels later stages. A final test stage stops the group's services on completion. If the final stage starts persistent services, stop the group from the services menu.

```json
{
  "configurations": [
    {"name": "verify-web", "steps": [["api", "web"], "integration"]},
    {"name": "api", "command": "npm run api", "readyPort": 8080},
    {"name": "web", "command": "npm run dev", "readyPort": 5173, "readyTimeoutMs": 60000},
    {"name": "integration", "command": "npm run test:integration"}
  ]
}
```

`readyPort` applies to workflow steps. `readyTimeoutMs` defaults to 30000 and accepts values from 1 to 600000 milliseconds.

### Reviewing Git changes

When you first open a local repository, choose **Enable Git and Review Changes** in the empty editor. The setting applies to all projects. Inlay opens the combined diff when there are changes. You can also run **Git: Show Uncommitted Changes** from the command palette. Find searches added and removed lines by default. Click the scope in the toolbar to cycle through Before, After and Both sides.

Use **Mark reviewed** in a file header and **Next unread** to continue. Progress counts reviewable sections and lists unavailable sections separately. Review both sections of a partially staged file. Staging or unstaging a whole file preserves its review mark when both sides of the diff stay identical. Review marks leave the index untouched. If the combined view of uncommitted changes is active on exit, reopening the workspace attempts to restore your position. Changed sections show **Recheck**. Stage or unstage a rename as a whole.

After choosing a base for the current branch, select **Review all**. When you finish reviewing and the branch advances, choose **Since review** to inspect the new changes. Branch, commit and workspace reviews share the last 16 sets of progress and notes, stored locally in plain text. Git object and file mode changes now invalidate review marks, so some older marks may need review after upgrading. The worktree menu offers separate reviews of commits and uncommitted changes.

Select code in the combined diff to add a line note. Each file can have multiple notes marked To fix, Question, Suggestion or Resolved. Open **Review notes** to jump to a location, check for changed content or select notes to copy as Markdown. Notes stay local until you share them.

In the worktree menu, choose **Compare worktree overlap…** and select two to six worktrees. Compare committed changes against a common base to see unique files, changes to different ranges in the same file and overlapping ranges. Overlap is a review hint. Once you finish reviewing another worktree’s local branch, confirm **Merge reviewed revision** separately. If the source advanced, review the new changes or merge only the reviewed commit. Compare again if the target changed. If the merge could overwrite ignored files, move them aside before retrying.

Use **GitHub: Pull Requests, Checks and Releases** in the Git menu or command palette to read open PRs, checks and workflows for the current commit, and recent releases on github.com. Select a PR for reviews and checks on its head commit. Lists load only the first page. Reviews on older commits, superseded decisions and decisions that may have newer updates are marked as historical. Select a check for the summary and annotations or open the full log on GitHub. Refresh manually for updates. To access a private repository, sign in to an authorized GitHub account in Inlay.

### Working with external tools

Select files or folders in the file tree and choose **Copy as Prompt** to put Markdown on the clipboard. Paste it into a tool of your choice or run external tools in the integrated terminal. Copying does not contact a model. Check for sensitive information before pasting.

**Copy Selection as Prompt** copies nonempty text selections in document order with relative paths and line numbers. The 1 MiB limit includes Markdown headers. Larger selections leave the clipboard unchanged.

Choose **Git: Copy Pending Changes as Prompt** from the command palette or open **⋯ → Changes** in the commit view. Both commits and copies use the Git index. Stage files, hunks or lines explicitly. With an empty index, choose **Stage All & Commit** or press ⌘↩ (Ctrl+Enter on Windows and Linux) in the message field. After confirmation, Inlay stages and commits all saved changes in the current repository, including untracked files. With a nonempty index, only staged changes are committed. By default only the current repository is included. Show All Repositories includes staged changes in other eligible repositories. Commit and Push and Commit and Sync act only on repositories included in that commit. Check the repository names, branches and file counts before confirming. Use the combined diff to review and stage changes, and open an individual diff to edit. When amending, only the new delta is included. Copying leaves the index and commit draft untouched.

The Markdown diff is for review only. It covers up to 64 files, 16 KiB per file and 64 KiB of patch text in total. Omissions are marked. Do not apply this summary as a patch.

Inlay does not call models directly. Old settings are ignored on load and removed the next time you save settings. Imports, exports and portable migrations filter out retired fields. Copies with retired fields or duplicate keys are reformatted without comments. Old shortcuts are not reassigned.

To remove old credentials, check `config.json`, the original local backup `config.json.bak` and previous exports. Look in `~/Library/Application Support/inlay/` on macOS, `$XDG_CONFIG_HOME/inlay/` (default `~/.config/inlay/`) on Linux, `%APPDATA%\inlay\` on Windows or `data/` next to the portable executable.

### Markdown writing

Markdown previews show alt text for remote images by default. Turn on **Remote Images** (`markdown.remoteImages`) to download images or display cached copies. Turning it off cancels downloads in all panes. Inlay keeps your existing explicit setting. Notebooks only display embedded images.

Run **Check Workspace Markdown Links** in the command palette to check files, images, wiki links and heading anchors. Select a result to jump to the reference. Checks respect workspace ignore rules and unsaved text. External URLs are skipped and anchors are checked within indexed documents. Incomplete results are flagged.

**Markdown Go to Heading** lists headings by level. **Markdown Move Section Up** and **Markdown Move Section Down** move a section with its children in one undo step. The status bar shows reading time. **Markdown Writing Statistics and Reading Time** includes selection statistics. Estimates use 250 words per minute, counting CJK characters individually.

After a local move or rename in the file tree, preview suggested changes to Markdown links, images and unambiguous single-line static JavaScript or TypeScript imports. When a connected language server registers a matching file rename handler, Inlay requests reference edits before moving files and offers them for review after a successful move. Accepted edits stay in the editor until you save them. Undoing the batch reverses reference edits. The file move is a separate operation.

### Batch edits

When replacing from a folder or file row in search results, check the scope, match count and number of files that a direct replacement would write to disk. An empty replacement deletes the matches.

Choose **Review and Select** when replacing across files or review a multi-file rename. Click a file name to inspect its diff. Use the checkboxes to choose which edits to apply. After closing the tab, run **Review Batch Edits** to resume. Apply changes to editor buffers, then save or use **Undo Last Batch Edit**. Closing or changing an affected document blocks batch undo. Replacement review allows up to 64 MiB of text and changes. **Replace Directly** writes unopened files to disk without batch undo.

Files larger than 16 MiB are searched line by line. Queries that can match across lines show a warning when coverage is limited. Hover to see affected paths or click to edit exclusions. Narrow the search or adjust the query before replacing matches in incomplete results.

### Workspace checkpoints and external edits

Use **Workspace Checkpoints** to save a named local snapshot, including unsaved edits in open files. Compare any two checkpoints or compare one with the workspace and select files and hunks to restore. Inlay creates a backup first. Text edits open in undoable buffers and reach disk on save. Close affected files before confirming creation, removal or renaming, which changes paths on disk immediately. Restoring does not change the Git index. Select up to 256 files per restore. Comparisons support up to 100,000 lines per file and 100,000 review entries. A unique content match across two paths appears as a rename. A failure may leave some path changes applied. Check the automatic backup before retrying.

Checkpoints cover indexed local UTF-8 text files. They skip common sensitive paths, symlinks and oversized files. Limits are 2 MiB per file, 20,000 files and 64 MiB per checkpoint, 12 checkpoints per workspace and 512 MiB overall. Storage is plain text and cannot detect every secret. The local history switch below also disables checkpoints.

When another program changes a file with unsaved edits, choose **Merge** in the conflict card. For text with a common base and up to 2 MiB and 100,000 lines per version, preview non-overlapping changes and choose your version, the disk version or both for each conflict. Edit the result before saving. You can still compare both versions when merging is unavailable.

### Local history

Use **Local History** in the command palette to compare saved versions or restore hunks against the current document. Restoring a whole version is undoable and changes the file on disk only when saved.

By default Inlay keeps plain-text snapshots of local text files up to 2 MiB in `history/` beside the state file. Saving or browsing history prunes entries older than 30 days, with limits of 30 per file and 128 MiB or 4,096 snapshots overall. Remote files are excluded. For sensitive documents, set `INLAY_DISABLE_LOCAL_HISTORY=1` before launch. Previously saved snapshots can be removed from that folder after quitting.

## Download

Visit the [Inlay Download Center (amazingboom.app/inlay)](https://amazingboom.app/inlay/?lang=en#downloads) for automatic platform detection, or grab packages directly from [GitHub Releases](https://github.com/boomytc/Inlay/releases):

| Platform | Installer | Updates | Notes |
| :--- | :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `Inlay-<version>-macos-arm64.dmg` | Built-in Sparkle auto-updates | M1 / M2 / M3 / M4 |
| **macOS (Intel)** | `Inlay-<version>-macos-x64.dmg` | Built-in Sparkle auto-updates | x86_64 Macs |
| **Windows (x64)** | `Inlay-<version>-windows-x64-setup.exe` | Signed in-app auto-updates | Terminal requires Windows 10 1809+ (ConPTY) |
| **Linux (x86_64)** | `Inlay-<version>-linux-x64.AppImage` | Signed in-app auto-updates | Portable single-file bundle, Wayland & X11 |
| **Linux (Ubuntu / Debian)** | `Inlay-<version>-linux-x64.deb` | System package manager | Native Wayland & X11 |

> [!NOTE]
> GitHub Releases mirrors desktop installers only. Update feeds, signatures and on-demand remote servers are hosted on `dl.amazingboom.app/inlay`. The macOS, Windows and AppImage feeds carry their respective update signatures.

Inlay uses `YY.MMDD.R` for releases. For example, `26.1227.1` is the first release on December 27, 2026, Beijing time. Only published releases count. Each day starts at 1.

### Verify Debian downloads

Download the installer to a trusted checkout of its release tag. From the repository root, use the [Ed25519 public key](release/common/update-public.pem) and OpenSSL 3 to verify the matching signature. Install only if verification succeeds.

```sh
deb="Inlay-$(cat VERSION)-linux-x64.deb"
curl -fSLO "https://dl.amazingboom.app/inlay/stable/$deb.sig"
openssl pkeyutl -verify -pubin -inkey release/common/update-public.pem -rawin -in "$deb" -sigfile "$deb.sig"
```

> [!TIP]
> - **macOS**: If Gatekeeper prompts on first launch, allow opening from **System Settings -> Privacy & Security**.

---

## License

Inlay is licensed under [GPL-3.0-or-later](LICENSE).

---

<details>
<summary><strong>Developers: Workspace Layout, Build &amp; Verification</strong></summary>

Requires the Rust toolchain specified in [rust-toolchain.toml](rust-toolchain.toml). End users installing prebuilt packages do not need to run these commands.

### Run & Verify

```sh
# Launch the desktop application
cargo run

# Workspace tests and file-size / layering checks
cargo xtask test
cargo xtask tidy

# Or run individual checks
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo doc --workspace --no-deps --locked
```

> On Windows (Git Bash / PowerShell), the repository uses LF line endings. Set `git config --global core.autocrlf false` to avoid line-ending mismatches during tests.

### Performance trends

`cargo xtask trend 300` indexes and searches a 5,000-file project, opens 64 tabs and cycles through edits, redraws and undos for 300 seconds in an offscreen test build. Unix runs also simulate 250 ms round trips over an in-process connection. Add `--desktop` in a graphical session for release-build startup, scrolling, typing and memory budgets.

Results append to `target/performance/trend.tsv` with a comparison in `summary.md`. Weekly and manual GitHub Actions runs retain reports for all three platforms. Compare like environments and durations, then confirm regressions on the same hardware.

### Local Packaging & Remote Server Binary

```sh
# Build local desktop application bundle
cargo xtask app

# Build the remote SSH server binary
cargo xtask server
```

### Workspace Layout

| Path | Responsibility |
| :--- | :--- |
| `crates/inlay` / `crates/inlay-app` | Application entry point, UI shell, workflows, themes, and updater |
| `crates/inlay-modules` / `crates/inlay-host` | Module contracts, switches, permissions, resource ownership and task generations |
| `crates/inlay-extensions` / `crates/inlay-components` | Declarative packages, official components and transport |
| `crates/inlay-platform` / `crates/inlay-process` | Paths, environment, background work and child processes |
| `crates/inlay-git` / `crates/inlay-tools` | Repository operations, log panels, formatters and external tools |
| `crates/inlay-formats` / `crates/inlay-json` / `crates/inlay-language` | View models, file detection, borrowed JSON and language data |
| `crates/inlay-editor` / `crates/inlay-vim` | Text engine, multi-cursor editing, and Vim modal state machine |
| `crates/inlay-typeset` / `crates/inlay-preview` | Markdown / TeX typesetting and PDF / EPUB / Office / media viewers |
| `crates/inlay-syntax` / `crates/inlay-lsp` / `crates/inlay-search` | Syntax lexing, LSP client, and workspace regex search |
| `crates/inlay-pty` / `crates/inlay-server` / `crates/inlay-watch` | PTY command blocks, SSH remote server, and file watching |
| `site/` & `release/` | Static website (`amazingboom.app`), packaging, and R2 release scripts |

</details>
