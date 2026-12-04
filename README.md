# Absolute Commander

A native Windows file manager written in Rust. Two folder panes stay side by side so you can browse either location and copy or move files between them.

![Absolute Commander with two sample files selected in the left pane and the delivery folder open in the right pane](docs/absolute-commander.jpg)

## Build and run on Windows

Install the stable Rust MSVC toolchain and Visual Studio C++ Build Tools with the Windows SDK. SQLite is bundled. Run these commands in PowerShell from the cloned repository.

```powershell
cargo build --release --locked
.\target\release\absolute-commander.exe
```

Both panes start in your Windows profile folder, with the left pane active. To start both panes in another folder, pass one folder path. To choose a different folder for each pane, pass two existing paths, left first. For example, this opens your profile on the left and the repository on the right.

```powershell
.\target\release\absolute-commander.exe "$env:USERPROFILE" "$PWD"
```

The x64 release uses the Microsoft Visual C++ v14 runtime. If Windows reports a missing `VCRUNTIME140.dll`, install Microsoft's x64 redistributable. [Microsoft runtime downloads](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-170)

## Working with files

Hidden folders appear by default in both panes and in **Open folder…** (Ctrl+O). To browse your application data, open **AppData** in your profile folder.

Press **Alt+P** to reach the PowerShell command line below the panes. For example, type `Get-FileHash -LiteralPath ` (including the space), press **Ctrl+Enter** to insert the focused filename, then press **Enter** or choose **Run**. A new Windows PowerShell window runs the command in the active pane’s folder and stays open for further commands.

Open a mounted Google Drive for desktop folder in either pane to rename files, copy them, or move them between folders or drives. Google Drive applies your account’s permissions. Ordinary FAT32 disks still show **Browse only**.

If a file with the same name already exists on Google Drive, choose **Review conflict…** and then **Replace existing file** to update that Drive file in place. Choose **Keep both** to give the incoming copy a separate name.

If a downloaded file has a Windows download mark that Google Drive cannot store, choose **Review mark…** in the transfer window. **Move without mark** verifies the file contents and removes the marked original. **Copy without mark** keeps the marked original on the source drive. Windows may no longer show download warnings for the transferred file. Choose **Skip** to leave that file in place.

### Copy, move, or delete a selection

1. Focus the right file list and press Ctrl+O to choose a destination. You can also enter a folder in its path field and press Enter. To go up one folder, double-click the `..` entry at the top of the list or select it and press Enter.
2. Select files in the left list. Check the count below it and the folder path in the pane marked **Destination**, then press **F5** to copy or **F6** to move. The **Copy** and **Move** buttons do the same thing. Selecting files in the right pane reverses the direction.
3. For a longer transfer, a small progress window shows the destination and how much has transferred. You can keep browsing. The window closes automatically when the work finishes. A quick transfer simply refreshes the affected folder. For a name collision, choose **Review conflict…**. If an item fails, choose **Details…** for its paths and the reason, then **Retry unfinished** when available.
4. Press **F8** or **Delete** to remove selected items. For a large folder, **Delete progress** shows which path is being checked, then how many items have been processed. Keep browsing either pane, or choose **Stop** to leave the remaining items in place. Windows uses the Recycle Bin where available and asks before permanent deletion.

## Keyboard shortcuts

Press **F1** in the workspace for shortcut help. Use the file commands with focus in either file list.

| Shortcut | Action |
|---|---|
| F2 or Shift+F6 | Rename one selected item |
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
| Shift+Tab | From a file list, reach Move, then Copy, when transfers are available |
| Ctrl+O | Choose a folder for the active pane |
| Alt+F1 / Alt+F2 | Choose a drive for the left / right pane. Enter opens the selected drive’s root. Esc cancels. |
| `Ctrl+\` or Alt+Home | Open the root of the active pane’s drive |
| `Ctrl+Shift+\` | Open the active pane’s folder in the opposite pane. Focus and selection stay in the active pane. Press Tab to work in the other pane. |
| Ctrl+L / Ctrl+F | Edit the folder path / search names under this folder |
| Alt+P | Focus the PowerShell command line. Esc returns to the active list and keeps your draft. |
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
