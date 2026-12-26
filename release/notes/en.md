## 0.0.107 · 2026-12-26

### New features

- **Workspace checkpoints**. Save named snapshots of local text files, including unsaved edits in open files. Compare snapshots or restore individual files and hunks to your workspace. Inlay creates a backup before restoring.
- **External changes**. When another program changes a file you are editing, preview a three-way merge and keep your edits, the disk version or both for each conflict.
- **Review notes**. Select multiple lines in a combined diff, add notes and track their status. Choose which notes to copy as Markdown.
- **Worktree comparison and merging**. Find overlapping lines across committed changes in up to six worktrees. Merge the exact revision you reviewed. Inlay checks the destination branch and looks for ignored files that the merge could overwrite.
- **GitHub overview**. Browse open pull requests, reviews, checks, workflow runs and recent releases in the editor. Approvals on older commits appear as prior reviews.

### Improvements

- **Tests and failure reports**. See when source changes make results outdated, rerun your last test selection and preview failure reports before copying them. Commit warnings flag partially staged sources and changes made by pre-commit formatting.
- **Services and ports**. Find local and SSH services and jump to their terminals. Use `readyPort` in a workflow to wait for a listening port before starting the next stage.
- **Worktree setup**. Choose copy rules and exclude sensitive local files when creating a worktree. After opening it, select and confirm the setup and startup tasks to run.

## 0.0.106 · 2026-12-26

### New features

- **Workspace navigation**. Type `#` in Quick Open to search symbols across the workspace. Right-click in the editor to preview definitions and references. With a compatible language server, jump to implementations or type definitions and explore call and type hierarchies.
- **Problems panel**. Browse language server diagnostics, terminal errors, Markdown link checks and LaTeX build results together. Filter by source, severity or keyword and jump to the relevant line.
- **Test Explorer**. Run a single Rust, Go or Python test from the gutter, or run tests by file, module or filtered list. Rerun just the failures.
- **Project tasks**. Run project commands locally or over SSH. Use `steps` in `.inlay/run.json` to combine sequential and parallel tasks. If a step fails, Inlay stops its peers and cancels later stages.

### Improvements

- **Git review**. Keep your review progress and file notes, then focus on changes since the last review. Review commits and uncommitted changes in other worktrees separately.
- **Moving files**. After a local move or rename, preview and select updates to Markdown links and images, static JavaScript and TypeScript imports, and references suggested by a language server. Save the edited files to write those changes to disk.
- **Multi-root settings**. Share file and formatting preferences in `.inlay-project`. When formatting on save or before a commit, Inlay gives priority to the settings in each file’s own folder.

## 0.0.105 · 2026-12-25

### New features

- **Review the current branch**. Choose a base branch or tag from the Changes toolbar in the Git sidebar. Step through committed file changes since the branches diverged. Local edits stay in your working tree.

### Improvements

- **Changes list**. Narrow sidebars prioritize filenames and status, with line totals for each group. Widen the sidebar to see per-file counts. Worktree counts now sit next to the heading, and expanded groups stand out.
- **Sync and remote setup**. With a clean working tree, the main button offers Push, Pull or Sync as needed. If the repository has no remote, choose Configure Remote to publish to GitHub or add a remote manually.
- **Git log**. Find author, date and path under Filters. Adjust or clear active filters directly, or use the funnel icon in narrow windows.

## 0.0.104 · 2026-12-25

### Improvements

- **Worktree management**. Create a worktree from the Git sidebar even when you only have the main worktree. Opening the repository log moves the controls next to branch search. The status bar menu is reserved for switching repositories and worktrees.
- **Worktree actions**. Use the row menu to compare branches, lock or unlock a worktree, or move it to a new path. If you moved a worktree in your file manager, choose **Repair Worktree** and enter its new location to reconnect it.

### Fixes

- When you start Inlay from source with `cargo run`, the integrated terminal now uses the same build as the app. A leftover helper from an earlier version no longer prevents the terminal from starting.

## 0.0.103 · 2026-12-25

### Improvements

- **Git sidebar**. Collapse Changes and Commit History independently. Fetch, pull, and push from the repository log in the bottom panel or an editor tab. You can undo or amend the latest unpushed commit directly from its history row.
- **Commit scope**. The main button shows how many staged files you’ll commit. With an empty index, choose **Stage All & Commit** and confirm to include all saved changes in the current repository, including untracked files. With a clean working tree, the button offers to push, pull, sync, or publish the branch as needed.
- **Confirmation checks**. If a file version or the commit message changes while you’re confirming, Inlay stops and asks you to review the changes. Undo also checks the repository and commit ID so it won’t undo a newer commit.

## 0.0.102 · 2026-12-25

### Improvements

- **Subproject commands**. The Run menu follows the active terminal tab, split pane, and working directory within the workspace. Projects with several build tools now have room for common commands from each tool.
- **Run in the current terminal**. Run ordinary commands in an idle shell in the same directory and keep your environment and history. When a command is running, you can open a new terminal, cancel, or interrupt the command and wait for the shell prompt to return.
- **Run again**. Click the icon next to the elapsed time to repeat the original command. The completion message no longer takes up the last line of output.

## 0.0.101 · 2026-12-25

### Fixes

- **Terminal history**. Reopening a project now leaves a single separator after the restored output. Inlay removes duplicate separators even when they wrapped in a narrow window and keeps matching text in ordinary command output.

## 0.0.100 · 2026-12-25

### Fixes

- **Save conflicts**. Inlay checks the original content before saving, even when another program rewrites a file in place and preserves its size and modification time. If the file changes again after a comparison or while you confirm an overwrite, the earlier approval no longer applies. Restoring an unsaved draft also checks the version on disk.
- **Large files and SSH**. Remote comparisons and overwrite checks now run in the background. Content checks return only a checksum, and following an append-only UTF-8 log downloads just the new text. If an external edit invalidates parts of a large local file, Inlay blocks the write and asks you to copy the edits you want to keep.
- **Git commits**. If staged content or file modes change after confirmation or during formatting, Inlay stops the commit and asks you to review the changes. Multi-repository commits check every target before committing to the first one. The review view also rechecks review marks after in-place edits.

## 0.0.099 · 2026-12-25

### Improvements

- **Review Git changes**. Jump straight to the current changes when enabling Git. Staged and unstaged changes appear in separate sections, and sections without a comparison are counted separately. Staging or unstaging a whole file keeps its review mark if both sides of the diff stay the same. In narrow windows, Find leaves the code and **Next unread** visible.
- **Review batch edits**. Global replacements and multi-file renames share a review tab. Select a file name to preview its diff and use the checkboxes to choose which files to change. After closing the tab, run **Review Batch Edits** to resume.
- **Close multiple tabs**. All tabs stay open until you decide whether to save or discard changes. Folder names distinguish files with the same name. Cancel to pick up where you left off.

### Fixes

- **Multi-repository commits**. **Commit and Push** and **Commit and Sync** only act on repositories included in the current commit. Check branches, file counts, and existing outgoing commits before confirming. An empty commit message now triggers a warning before formatting starts.
- **Save conflicts**. Inlay detects when another tool replaces a file with a different file of the same size and modification time. On Windows, file IDs distinguish replacements even when creation times also match. Auto-save pauses during close confirmation so it cannot write changes you intend to discard.
- **Large-file search**. Regular expressions that can span lines still find single-line matches in files larger than 16 MiB. Search reports the limitation even with zero matches and lets you inspect and exclude affected files. Replacement is blocked while results are incomplete.
- **Markdown editing**. Pasting a URL into a link or image destination no longer nests links. Local image paths are still checked after resizing. Saving a new document as Markdown preserves two trailing spaces for hard breaks by default. Save As also respects **Save Without Formatting**.
- **Excel durations**. Previewing and copying elapsed times preserves hours beyond 24. For example, 36 hours can now appear as `36:00`.

## 0.0.098 · 2026-12-24

### New features

- **Resume a code review**. In **Git: Show Uncommitted Changes**, mark files as reviewed and choose **Next unread** to continue. If you quit during a review, Inlay tries to restore your position when you reopen the workspace. Reviewed content that changes again is marked **Recheck**. Review marks leave the Git index untouched.

### Improvements

- **Find changes**. Combined diffs search added and removed lines by default. Switch to Before, After, or Both sides to widen the search. Tabs show the file count, and added or deleted text files use a single column. When you first open a local repository, you can enable Git and view changes from the empty editor.
- **Batch replacement**. Replacing from a folder or file row now shows the number of matches, affected files, and files a direct replacement would write to disk. Review is the default action. An empty replacement explicitly prompts for deletion.
- **Document views**. The interface distinguishes formatted editing from read-only previews. Notebook cells warn when saved output may be stale after a code edit.

### Fixes

- **File conflicts**. If Inlay cannot compare a large file in full, it preserves unsaved edits and the conflict warning. Resolving identical versions keeps undo history intact.
- **Publish to GitHub**. An initial commit includes only selected files and preserves other staged content. Publishing waits for a successful scan and reports whether it created an empty repository or pushed a commit.
- **Renamed files**. Diffs use the original path for the earlier version. Staging or unstaging a rename handles both paths together to avoid committing just the deletion.
- **Markdown search**. Clicking Next keeps the search in the preview pane. Replace no longer directs keyboard input to a hidden field.

## 0.0.097 · 2026-12-19

### New features

- **Git hosting accounts**. Manage accounts from Settings → Git or the Command Palette. Sign in to GitHub and GitHub Enterprise in your browser, import an existing `gh` account, or add personal access tokens for GitHub, GitLab, Gitea, Bitbucket, and self-hosted instances. Keep multiple accounts side by side with a default account and per-repository bindings.
- **Clone from GitHub**. Browse and filter your personal and organization repositories by account in the Clone dialog. Cloned repositories bind to the selected account automatically.
- **Publish to GitHub**. Run “Publish to GitHub…” from an uninitialized folder or a local-only repository. Choose the name, owner, visibility, and protocol, pick files for an initial commit when needed, and initialize, commit, create the repository, and push in one step.
- **Remote manager**. View and manage repository remotes in one place to add, edit URLs, rename, fetch, copy, open in your browser, or remove them.

### Improvements

- **Scoped credentials and authentication guidance**. Account tokens are stored in a dedicated OS keychain service and applied per host for local and WSL repositories without forwarding local tokens to remote SSH hosts. Authentication failures preserve key diagnostics and provide quick actions to sign in again or manage accounts.

## 0.0.096 · 2026-12-16

### Improvements

- **A cleaner notebook layout**. Headings flow directly into the text. Code cells show the language in the lower right, with execution counts and folding controls in the left margin. Results follow the code without line numbers. Search and copy exclude cell labels.
- **Large notebooks**. Inlay lays out cells near the viewport first. It builds the text index when you search or select across sections. Hidden tabs release image, table, and preview caches.
- **On-demand loading**. Opening general settings no longer probes the terminal or formatting tools. Language extensions load and compile highlighting rules on first use. Their comment and indentation settings now apply while editing.
- **Markdown images**. Remote images show alternative text by default. You can enable remote images in Settings. Inlay keeps your existing choice and cancels pending downloads in every pane when you turn the option off.

### Fixes

- **Disabling the terminal**. With close confirmation enabled, Inlay checks running tasks across windows before disabling the terminal. Canceling preserves sessions and settings, including during configuration imports and reloads.
- **Switching projects**. Late Git results can no longer overwrite the current repository. Disabling Git cancels automatic fetches and removes extra watches. Language servers stop when the last matching document closes.
- **SSH**. Multiple windows can share one connection. Canceling a connection or closing the last user cleans up the associated processes and private control socket.
- **Tabs and edits**. Tool output preserves reading and diff tabs with the same title. Inlay discards outdated formatting results even after you undo an edit.
- **Offline use**. Reinstalling the same extension version refreshes its contributions. Extensions can be installed disabled at the syntax limit. Verified offline components work with a read-only cache.

## 0.0.072 · 2026-12-16

### New features

- **Read Jupyter notebooks**. Open an `.ipynb` file to view Markdown, equations, code, saved outputs, and embedded images. No Python installation is required. Preview never runs code or automatically loads external resources.
- **Switch between preview and JSON**. Choose JSON in the tab bar to edit the source. Switch back to preview to see unsaved changes without losing undo history. Inlay remembers your preferred view.
- **Install extensions offline**. Go to Settings → Modules → Extensions to install themes, file icons, syntax rules, and keymaps from a local folder. Review conflicts before installing. Your personal settings take priority. You can disable, roll back, or uninstall an extension at any time.

### Improvements

- **Long outputs**. Collapse notebook cells and outputs independently. Expand long logs in pages and copy complete code cells. Notebook windows share a 32 MiB cache for displayed images.
- **Faster searches**. Vim search responds faster in large files with many matches.
- **Tabs and modules**. Hidden tabs release image and table data while retaining selections and reading positions. Disabling a module cancels its background work. Tool output preserves terminal tabs and Git logs with the same title.
- **Component verification**. Official packages verify the terminal helper signature before launch. Remote connections fetch the server for the target platform and reuse verified copies.

## 0.0.056 · 2026-12-15

### Fixes

- **Drag and drop in Markdown preview.** Moving a block could merge adjacent lists when parsing took longer than usual. Inlay now checks the document structure before applying a move and preserves edits made while the check runs.

## 0.0.055 · 2026-12-15

### Improvements

- **Outline has moved out of the file tree.** Click the Outline button at the bottom right of the status bar to open or close it. Outline docks on the right by default. You can drag it to the bottom. Existing `sidebar` settings now open Outline on the right.
- **Navigate Outline from the keyboard.** Press `⌘7` on macOS or `Alt+7` on Windows and Linux to focus Outline. Press it again to close the Outline tab. Use `Enter` to jump to the selected item or `Esc` to return to the editor. Both keep Outline open.
- **Each workspace remembers its layout.** Reopening a folder restores the Outline tab and panel layout. Outline starts closed in new folders. Canceling Find in Files restores the previous Bookmarks tab and maximized panel state while preserving any layout changes you made during the search.

## 0.0.054 · 2026-12-15

### Improvements

- **Readability hierarchy and keyboard focus rings**: Raised default code font size to 13, UI font sizes to 14/13, and list/breadcrumb row heights to 26px (keeping terminal at 12 and Markdown preview body at 15). Improved line number and secondary text contrast across all four built-in themes, added a keyboard-only 1px accent focus ring across lists and the preview mode switcher, and softened row selection when the window is unfocused.
- **Split divider, adaptive mode switcher, and narrow-window fallback**: Added a centered rounded split handle with a widened 13px hit zone and live ratio pill while dragging, automatically disabling drag when no adjustable room remains. Upgraded the top-bar Source / Split / Preview switcher into an adaptive three-segment control with keyboard navigation. When narrowed below split threshold, each tab independently falls back to its last interacted side—unifying display mode, drawing bounds, hit-testing, and keyboard focus across Markdown, CSV/TSV, SVG, LaTeX, and Mermaid—and restores the saved split ratio once widened.
- **Large global search disclosure and navigation**: Files with more than 10 matches now show the first 5 matches by default with an inline “Show N more” control while keeping scroll position stable during streaming results. `F4`/`Shift+F4` follows tree display order from directories through folded or collapsed entries across the full match set, and narrow sidebars use tail-first path truncation with full-path tooltips.
- **Off-screen cursor indicator and preview image viewer**: When the editor caret scrolls out of view, a clickable direction indicator appears next to the status bar line/column readout to smoothly recenter without losing selection. Markdown preview images now offer a top-right expand button opening a cache-reusing read-only viewer that fits oversized images cleanly and preserves preview focus, text selection, and scroll position on close.

## 0.0.053 · 2026-12-14

### Improvements

- **Cleaner visuals and overlap fixes**: Git log details and diff file lists now use compact `+N −M` stats without color blocks and size filenames dynamically to prevent overlaps; the log filter bar omits redundant “All” labels when inactive and protects active filters and Clear Filters in narrow layouts. Diff headers group toolbar actions with subtle dividers, preserve the right-pane version title in narrow splits, and drop duplicate paths on the left pane. Inline blame hides automatically when the blame gutter is open and avoids overlapping wrapped inlay hints or line endings.
- **Command palette and settings clarity**: Command palette skips duplicate subtitles in English or when titles match, and truncates long titles and filenames cleanly before right-aligned shortcuts and badges. Settings keeps helpful per-row descriptions during search or Modified filtering, prevents “Reset” from colliding with controls, and shows “Modified · Search Results” when both filters are active.
- **Focus, split preview, and terminal polish**: Pressing `Esc` with the find bar open in diff, combined diff, or hex views now closes the find bar first. Pressing `Esc` in the Git panel unwinds comparison selection, exits maximized mode, and returns focus to the editor, and both the file tree and Git log handle `Esc` cleanly even when filters match zero items. Preview tabs are now isolated per split pane, running tasks in an editor terminal no longer displaces a bottom Git panel, toggling out of an editor terminal returns to the previous code tab, and editing or reverting in the read-only combined diff shows a subtle status bar hint.
- **Multi-repo commit and reset safeguards**: When staged changes span multiple repositories, the Commit view highlights the repository count with a removable scope pill and asks for confirmation with the repository list before committing. Soft and mixed resets now open a lightweight confirmation showing the target commit, upstream impact, and any staged changes affected by a mixed reset.

## 0.0.052 · 2026-12-14

### Improvements

- **Git workflow polish**: Simplified the sidebar commit history header, made the status bar sync control push directly when only ahead, and added removable active pills beneath the Commit button for Amend, Fixup/Squash, Sign-off and Skip Hooks alongside an inline hint when changes are unstaged. Long-running Git operations now promote to a cancellable progress notice, and destructive confirmations use a danger-styled primary button.
- **Panel coordination and responsive status bar**: Bottom Git and terminal panels coordinate cleanly while coexisting when docked on the right; opening files or switching editor tabs exits maximized Git panel automatically, and overflowing Git panel tabs scroll horizontally. In narrow windows, the status bar protects the message area and core controls, truncates long branch and worktree names, and adds tooltips (with full names) for line ending, encoding, indentation, language, branch and worktree.
- **Narrow find bar and shell polish**: The editor find bar adapts to a compact two-row layout in narrow splits and adds smooth animations for opening, expanding Replace, and the `⌃Tab` switcher. Sidebar, outline and terminal dividers share unified hover highlights, outline and terminal dividers reset on double-click, and the empty editor welcome view adapts to narrow splits with Command Palette and Recent Files actions.
- **Search workflow and file tree filtering**: Added an “Open in Sidebar to Replace” button to the floating search dialog and active scope badges to the docked search tab. Added “Filter by Name” to the file tree toolbar and overflow menu, plus an inline clear button for tree and Git log search fields.
- **Context-aware picker footer**: Quick Open now offers clickable `>` command, `@` symbol and `:` line mode hints in its footer, Recent Folders moves the New Window shortcut hint to the footer to free input width, and picker modes show context-specific action labels.
- **Settings and Quick Setup enhancements**: Settings search matches configuration keys and surfaces disabled modules with one-click enablement. Added a Modified filter and quick Config file access, remembered the last settings page and scroll position within a session, added “Run Quick Setup Again” under General, and added module descriptions with consistent button labels in Quick Setup.

## 0.0.051 · 2026-12-14

### Improvements

- Commit History in Git settings now supports Automatic, Always Show and Off (while remaining compatible with previous boolean values). In Automatic mode, the sidebar commit history smoothly hides whenever a repository Git log is visible, stays visible for single-file history, and preserves your manual collapse state when the log closes.
- Simplified the sidebar commit history header by hiding tool buttons while collapsed and removing the duplicate refresh button already available in the Commit view toolbar.

## 0.0.050 · 2026-12-13

### Improvements

- Inlay now checks for updates every 6 hours on macOS, Windows and Linux and retries after 30 minutes if a check fails. Restarting the app keeps the previous check time to avoid unnecessary requests.
- Available updates still appear in the status bar. You can continue from the same prompt after restarting without waiting for another automatic check. Manual checks in Settings → About remain available even when automatic checks are off.

## 0.0.049 · 2026-12-13

### Improvements

- Open projects immediately and revisit Quick Setup from the start page. Related commands are grouped in the palette. Existing shortcuts still work.
- Place the terminal panel at the bottom or on the right. Tabs, splits and editor terminals remain available. Restoring an older session merges its terminal panels.
- SSH connections download and verify the remote service on demand.

### Changes to existing workflows

- Git commits include only staged changes. Stage files, hunks or selected lines first. An empty index no longer triggers a commit of all changes. The current repository is selected by default. Enable Show All Repositories to include others. Use the combined diff for review, search and staging, and open a file diff to edit.
- Open audio and video in system apps. Built-in playback, transcoding and audio/video comparisons have been removed. Image comparisons remain available. HTTP request files retain editing and syntax highlighting. Built-in request execution and custom wallpapers have been removed.

### Fixes

- If another tool changes the contents of an open diff, staging a line or hunk now prompts you to refresh so that unseen edits cannot be staged by mistake.
- Formatting before a commit preserves edits made while the formatter runs and keeps them out of the commit.

## 0.0.048 · 2026-12-13

### Fixes

- Fixed an issue that could cause background checks on macOS to miss new versions. Update feeds and installers now distinguish full downloads from partial requests on all platforms.
- Windows updates no longer depend on the PowerShell `Get-FileHash` command. If an older version finishes downloading an update but stays on the same version, download the latest installer from the Inlay website and run it once over your existing installation.

## 0.0.047 · 2026-12-13

### Improvements

- This stable release removes built-in model requests and Git commit message generation. Copy selections or pending changes as Markdown prompts for your preferred tools. Saving settings removes old model fields. Existing backups may still contain credentials.

### Fixes

- On Windows, saving files or backing up settings now stops if a directory occupies the destination, leaving the directory and its contents intact.

## 0.0.046 · 2026-12-12

### Improvements

- Copy Pending Changes as Prompt is available in the command palette and the Changes submenu in the commit view. Copy checked lines, changes across repositories or staged changes without writing to files or the index.

## 0.0.045 · 2026-12-12

### Improvements

- Copy Selection as Prompt puts selected text, relative paths and line numbers on the clipboard in document order. It supports multiple selections and unsaved edits.

## 0.0.044 · 2026-12-12

### Improvements

- Removed built-in model requests, AI settings and Git commit message generation. Copy as Prompt remains available in the file tree. Saving settings removes old model fields and new exports filter them out. Keep original configuration backups private as they may contain credentials.

## 0.0.043 · 2026-12-12

### Fixes

- Clicking View next to Release Notes in Settings → About now opens the release notes in Inlay.
- On the About page, the hover highlight and click target now cover the full link and arrow, including the start of the website address.

## 0.0.042 · 2026-12-12

### Improvements

- This stable release adds replacement safeguards, local history, batch review and undo, Markdown link checks, section reordering and reading statistics. Linux .deb downloads now have detached Ed25519 signatures and verification instructions.

## 0.0.041 · 2026-12-12

### Improvements

- Remove the obsolete Replace All button label from both language catalogs.

## 0.0.040 · 2026-12-12

### Improvements

- Check Markdown references and anchors across the workspace, jump to broken links and headings, reorder sibling sections, and see document and selection statistics with reading time.

## 0.0.039 · 2026-12-12

### Improvements

- Review diffs and select files for workspace replacements and multi-file renames. Undo the reviewed edits together, with protection against later changes.

## 0.0.038 · 2026-12-12

### Improvements

- Browse Local History from the command palette, compare saved versions, and restore individual hunks or the entire document without Git.

## 0.0.037 · 2026-12-12

### Improvements

- Prevent overlapping search replacements, reject stale confirmations, and respect read-only mode and documents open in other windows.

## 0.0.036 · 2026-12-11

### Improvements

- Streamlined desktop builds to mainstream targets (macOS Apple Silicon / Intel, Windows x64 NSIS installer, Linux x86_64 AppImage and .deb) while keeping all remote SSH server builds.
- Removed unused packaging and updater branches to speed up release CI.

## 0.0.035 · 2026-12-11

### Improvements

- Switched in-app homepage and changelog links to `amazingboom.app/inlay`.
- Installed required Windows packaging tools in release CI and removed sponsorship links from About settings.

## 0.0.034 · 2026-12-11

### Improvements

- Switched default update feeds and release notes delivery to `dl.amazingboom.app/inlay`.
- Improved cross-platform update fallback behavior and file metadata checks.
