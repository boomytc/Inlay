## Unreleased

- **Workspace navigation**. File tree guides end at the last child, and the focus ring follows the keyboard cursor during multi-selection. The project toolbar lines up with the document path. Sidebar and preview controls now share the same selection style.
- **File filtering**. Fixed a crash when collapsing a folder after filtering the file tree by name.
- **Tabs and status bar**. Folder names are easier to read on tabs with identical filenames. The active tab keeps its close button in view as the window narrows. Cursor positions, page numbers and image dimensions use tabular digits, and the status bar highlights open panels.

## 26.1227.1 · 2026-12-27

### Inlay’s first date-based release

- **Check your version**. Open About or run `inlay --version` to see when your version was released. `26.1227.1` is the first release on December 27, 2026, Beijing time.
- **Check for updates**. The macOS, Windows and Linux packages share one version number. The last number indicates the order of releases on the same day.

### Fixes

- **Saving large files on Windows**. Inlay checks the original contents for external edits even when the file size and timestamps stay the same.
