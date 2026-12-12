# Absolute Commander

A native Windows file manager written in Rust. Two folder panes stay side by side so you can browse either location and copy or move files between them.

The colored header identifies the active pane. The cursor follows the arrow keys while checks stay on the items you mark. The opposite header shows the transfer direction and destination. Use the clickable F1–F10 strip or work entirely from the keyboard.

## Build and run on Windows

Install the stable Rust MSVC toolchain and Visual Studio C++ Build Tools with the Windows SDK. SQLite is bundled. Run these commands in PowerShell from the cloned repository.

```powershell
cargo build --release --locked
.\target\release\absolute-commander.exe
```

On the first launch both panes open in your Windows profile, with the left pane active. Later launches restore your folders, cursor positions, active side and sorting. Explicit startup paths take priority. Pass one folder to open it on both sides or two folders, left first. This opens your profile on the left and the repository on the right.

```powershell
.\target\release\absolute-commander.exe "$env:USERPROFILE" "$PWD"
```

The x64 release uses the Microsoft Visual C++ v14 runtime. If Windows reports a missing `VCRUNTIME140.dll`, install Microsoft's x64 redistributable. [Microsoft runtime downloads](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170)

## Working with files

Hidden folders appear by default in both panes and in **Open folder…** (Ctrl+O). To browse your application data, open **AppData** in your profile folder.

Press **Ctrl+Shift+F** to jump to a name in this list. Type the start of the name, use the arrows to cycle through matches, then press Enter to keep your place or Esc to go back. Use **Ctrl+F** to search this folder and its subfolders. Esc returns from the results to the original folder, cursor and marks.

Use **Ctrl+Q** for Quick view in the opposite pane. Move the cursor to read the next file or inspect another image. The destination path stays in view. Ctrl+Page Up and Ctrl+Page Down scroll text or change PDF pages. Esc closes Quick view. Text, basic Markdown, supported images and PDF pages use bounded previews. Large or unsupported files show a notice.

Start typing in either file list to enter a PowerShell command, or press **Alt+P** to focus the command line. For example, type `Get-FileHash -LiteralPath ` (including the space), press **Ctrl+Enter** to insert the focused filename, then press **Enter** or choose **Run**. A new Windows PowerShell window runs the command in the active pane’s folder and stays open for further commands.

Type the start of a previous command to see matches from your last 100 distinct commands, including earlier sessions. Use **Down** or **Up** and **Enter**, or click a match, to put it in the field. You can edit it before running it.

Open a mounted Google Drive for desktop folder in either pane to rename files, copy them, or move them between folders or drives. Google Drive applies your account’s permissions. Ordinary FAT32 disks still show **Browse only**.

If a file with the same name already exists on Google Drive, review the comparison and choose **Replace existing file** to update that Drive file in place. Choose **Keep both** to give the incoming copy a separate name.

If a downloaded file has a Windows download mark that Google Drive cannot store, choose **Review mark…** in the transfer window. **Move without mark** verifies the file contents and removes the marked original. **Copy without mark** keeps the marked original on the source drive. Windows may no longer show download warnings for the transferred file. Choose **Skip** to leave that file in place.

### Copy, move, or delete a selection

1. Focus the right file list and press Ctrl+O to choose a destination. You can also click the path or press Ctrl+L to edit it. Enter opens the folder and Esc cancels the edit. Open `..` or press Backspace to go up a level.
2. Press Tab to return to the left list. Use Insert to mark files or click in the check column. Check the marked count and the **Destination** path, then press **F5** to copy or **F6** to move. With no marks, Commander selection acts on the file or folder under the cursor. The parent row `..` never counts. Tab reverses the direction.
3. Keep browsing during a transfer. For a name collision, compare the two files in the progress window. **Keep both** suggests a name. The final result shows what actually arrived. Choose **Reveal** to jump to the new file or **Details** to inspect the batch. **Decide later** leaves a conflict pending. Use **Ctrl+F6** to reach it again. For failures, inspect the paths and reason, then use **Retry unfinished** when available.
4. Press **F8** or **Delete** to remove selected items. For a large folder, **Delete progress** shows which path is being checked, then how many items have been processed. Keep browsing either pane, or choose **Stop** to leave the remaining items in place. Windows uses the Recycle Bin where available and asks before permanent deletion.

## Personalize the workspace

Open **Options** to switch between light and dark, choose teal or blue, change row spacing, adjust the filename font, or show and hide columns in the active pane. Turn off **Commander selection** for conventional Windows list selection. Drag the divider to resize both panes. **Ctrl+D** opens pinned and frequently used folder pairs.

On normal exit, the app saves settings and workspace locations in `%LOCALAPPDATA%\Absolute Commander\workspace.sqlite3`. Turn off **Restore workspace on launch** to clear saved locations and unpinned pairs on exit. Pinned pairs, display preferences and the separate command history remain. Marks, command drafts and transfer results stay in the current session.

## Keyboard shortcuts

Press **F1** in the workspace for shortcut help. Use the file commands with focus in either file list.

| Shortcut | Action |
|---|---|
| Insert / Space | Toggle a mark and advance / toggle in place |
| Shift+Up / Shift+Down | Mark a range while moving |
| Numpad + / − / * | Mark files by mask, unmark by mask or invert marks. The Edit menu also offers these actions. |
| Esc | Cancel the current edit, search or preview. In an ordinary list, clear marks. |
| F2 or Shift+F6 | Rename one marked item or the current item when nothing is marked |
| F3 | Open the focused text file in a resizable, read-only viewer. Press Esc to return to the file list. |
| F4 | Edit the file with its registered Windows editor |
| F5 | Copy selected items to the opposite folder |
| F6 | Move selected items to the opposite folder |
| F7 or Ctrl+Shift+N | Create a folder in the active pane |
| F8 or Delete | Move selected items to the Recycle Bin where available. Permanent deletion requires confirmation. |
| Shift+Delete | Permanently delete the selected files and folders, including their contents. Review the paths and confirm to bypass the Recycle Bin. |
| F9 | Activate the menu bar |
| F10 | Close Absolute Commander. If a transfer is active, choose whether to stop it. |
| Up / Down | Move to the previous or next row in the focused file list |
| Enter | Open the focused item. After a folder opens, continue with Up or Down. Enter on `..` returns to the parent and highlights the folder you left. |
| Tab | Switch from either file list to the opposite pane |
| Ctrl+U | Swap the left and right folder views. Focus stays on the same side. |
| Ctrl+D / Ctrl+B | Open folder pairs / toggle the function strip |
| Ctrl+Left / Ctrl+Right / Ctrl+Num 5 | Move the divider left or right / restore equal widths |
| Ctrl+Q | Toggle Quick view of the current file |
| Shift+Tab | From a file list, reach Move, then Copy, when transfers are available |
| Ctrl+O | Choose a folder for the active pane |
| Alt+F1 / Alt+F2 | Choose a drive for the left / right pane. Enter opens the selected drive’s root. Esc cancels. |
| `Ctrl+\` or Alt+Home | Open the root of the active pane’s drive |
| `Ctrl+Shift+\` | Open the active pane’s folder in the opposite pane. Focus and selection stay in the active pane. Press Tab to work in the other pane. |
| Ctrl+L / Ctrl+F | Edit the folder path / search names under this folder |
| Ctrl+Shift+F or Alt+typing | Fast find in the current list. Menu shortcuts and Alt+P take precedence. |
| Alt+P | Focus the PowerShell command line. Esc dismisses history matches, then returns to the active list while keeping your draft. |
| Ctrl+Enter or Ctrl+J | From a list or the command line, insert the focused name at the caret. A nested search result includes its path relative to the search folder. |
| `Ctrl+Shift+[` / `Ctrl+Shift+]` | Insert the active / opposite folder path as a PowerShell argument |
| `Ctrl+[` / `Ctrl+]` | Insert the left / right folder path |
| Backspace | From either file list, open the parent folder and highlight the folder you left |
| Alt+Left / Alt+Up | Go back / go to the parent folder |
| Ctrl+C, Ctrl+X, Ctrl+V | Copy, cut, or paste files in a list |
| Ctrl+R | Refresh the active folder |
| Ctrl+F6 / Ctrl+Shift+F6 | Cycle forward / backward between the workspace and visible progress windows |

In the viewer, use Page Down to read, Ctrl+A to select all displayed text, and Ctrl+C to copy a selection. You can read UTF-8 files or UTF-16 files that have a byte-order mark. For files larger than 64 KiB, the footer tells you that only the beginning is shown.

## Development and testing

Run the test suite from the repository root on Windows.

```powershell
cargo test --release --locked
```

The build embeds the application icon, DPI manifest, and common-controls manifest. The app uses the current user's filesystem permissions. A pending replacement can leave a private recovery record under `%LOCALAPPDATA%\Absolute Commander\Recovery` so the app can locate the preserved original after restart.

## Project documentation

- [Product vision](docs/Vision.md) — the file handoff the project aims to improve.
- [Product requirements](docs/Product-Requirements.md) — supported workflows and acceptance criteria.
- [UX walkthrough](docs/UX_Design.md) — the two-pane workspace, keyboard interactions, and conflict dialogs.
- [Technical design](docs/Technical-Design.md) — implementation details, tested configurations, and pending qualification work.
