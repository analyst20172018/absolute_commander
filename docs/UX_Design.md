# 4. UX design

**Absolute Commander for Windows** · Design proposal · Usability sessions pending

## Implemented desktop workspace

The workspace opens with two folder panes side by side and the left pane active. By default both show the user’s Windows profile folder. To change either location, focus its list and choose **File → Open folder…** (Ctrl+O), or enter a path in that pane and press Enter. Canceling the picker keeps both locations.

Hidden folders appear in both panes and in the folder picker. For example, open **AppData** from the profile folder to browse **Local**, **LocalLow**, or **Roaming**.

To switch drives, press Alt+F1 for the left pane or Alt+F2 for the right pane. A menu opens below that pane’s path field with its current drive checked. Press a drive letter, or use the arrow keys and Enter, to open the drive’s root and focus its file list. Esc returns to the control you started from. Both shortcuts also appear in the **Go** menu and F1 help.

Open a mounted Google Drive folder in either pane. With one file selected, **Rename**, F2, and Shift+F6 act on that file. F5 (**Copy**) and F6 (**Move**) send the selection to the folder open in the opposite pane. Ctrl+C, Ctrl+X, and Ctrl+V work across the two drives. A provider permission error appears on the attempted operation.

If the destination cannot keep a file’s Windows download mark, the progress window offers **Review mark…**. The dialog shows the source and destination and explains that Windows may no longer warn when opening the transferred file. **Copy without mark** keeps the marked original. **Move without mark** removes the original after verification. **Skip** leaves the file in place. Focus starts on **Decide later** and Esc also leaves the decision pending.

An ordinary FAT32 disk shows **Browse only** in the pane’s item summary and accessible list name. Folder navigation, search, and opening files remain available. File-changing controls and transfers involving this pane are disabled.

Longer copies, moves, and clipboard pastes each open a small progress window. It shows the destination, item counts, and bytes transferred for the current file when available. You can keep browsing either folder. Press Ctrl+F6 to cycle between the workspace and visible progress windows, or Ctrl+Shift+F6 to go backwards. Once all items finish or are deliberately skipped, the window closes automatically. The affected folder lists refresh. A quick success finishes without flashing a window. A name conflict shows the window immediately with **Review conflict…**. If the app has a preserved original from an interrupted replacement, **Review recovery…** appears in the workspace.

When deleting a large folder, **Delete progress** opens without moving focus from the workspace. Delete and F8 show the current path and number checked during **Checking files and folders…**, then the number processed out of the total. After Shift+Delete is confirmed, the window shows the current path and a running count as items are permanently deleted. **Stop**, Esc, or closing the progress window requests a stop. The window closes when the worker finishes. Each removed link or junction counts as one item, even if it points to a folder or its target is missing. Its target stays in place. If an offline folder cannot be checked for children, permanent deletion still needs confirmation and Windows can refuse to remove the folder if it contains files. The workspace reports the outcome, and any errors open in a scrollable list with the affected paths.

Press F1 in the workspace to look up shortcuts. From either file list, F3 opens the text viewer and F4 opens the file with its registered Windows editor. F7 opens the new-folder dialog and F8 invokes the same Delete action as the toolbar. Ctrl+R refreshes the active pane. F9 activates the menu bar and F10 exits through the usual close flow.

From either file list, press `Ctrl+\` or Alt+Home to open the root of its drive. Press `Ctrl+Shift+\` to open the same folder in the opposite pane. The active pane keeps focus and its selection. In search results, both commands use the folder where the search started. Press Tab to work in the opposite pane. If its location changed, Alt+Left there returns to its previous folder. Both commands appear in the **Go** menu and F1 help.

Press Ctrl+U in either file list to swap the two folder views. If you start on the left, the folder from the right appears under your keyboard focus on the left. The selection, scroll position, search results, and history move with each folder. Press Ctrl+U again to restore the previous arrangement. The **Go** menu and F1 help also list this shortcut.

The workspace uses native name-entry dialogs for create and rename. An occupied or invalid name returns to the editor with the attempted name retained. Selected names carry a yellow marker and a black outline follows keyboard focus. Both file lists stay visible at narrow widths.

Earlier native builds were exercised with the Atlas handoff, search and **Show in folder**, independent selections, and stopping at a conflict. The linked screens below describe the current workspace for participant sessions.

A coordinator is delivering twelve revised drawings. Two projects have a folder called `Delivery`. One already holds a signed drawing. The interface must answer three questions at the moment each matters. *Where am I sending these files? Which version am I keeping? What still needs my attention?* [Product vision](Vision.md) · [Product requirements](Product-Requirements.md)

The [walkthrough](#revisions) is a clickable paper prototype. Follow the action links to change screens. A moderator can present one screen at a time and advance it when someone points to a control or names a key. All paths, dates, and files below are fictional.

## Workspace and interaction rules

**Folder layout.** Each pane has an editable path and search within that folder. Below a drive root, `..` is the first row in every sort order, even in an empty folder. When you enter a folder, the first row receives the focus outline as soon as the list is ready. The file selection starts empty. Press Down to move from `..` to the first folder or file. If you switch panes or focus another control during loading, focus stays there. Double-click `..` or focus it and press Enter to open the parent in the same pane. The folder you just left is highlighted, so Enter opens it again. Back returns to the previous location. Drive roots and search results omit the `..` row. Item counts and file commands use only the folder contents or search matches. Each pane keeps its own path, selection, and scroll position. Opening a document hands it to its Windows-associated application.

**Visual style (Highlighter).** The workspace uses a paper-white background, black ink, and Segoe UI. Folder names and command labels use its Semibold face. Filenames, paths, and shortcut hints use Regular. Marker yellow highlights selected names and the **Copy** command while a transfer is possible. Thin rules separate the command bar and the two panes. Secondary text uses a gray with at least 4.5:1 contrast. In Windows contrast themes none of this styling applies, and every control uses standard Windows rendering and system colors.

**Command bar.** The command bar stays in a horizontal row above the panes. Each command shows its name followed by its function key in muted text, for example **Copy F5**. **Copy F5** and **Move F6** sit together alongside **Rename F2** and **Delete… F8**. Copy is filled with marker yellow while the selection can be copied. Unavailable commands are grayed. Buttons are sized to their labels. When the row runs out of space, the shortcut text drops before the command name. In Windows contrast themes, the commands use standard Windows text buttons.

**PowerShell command line.** The command field and **Run** share one row below both panes. Press Alt+P to edit a command. Enter or **Run** opens Windows PowerShell in the active pane’s folder and clears the field. Read the output or continue at the PowerShell prompt. If the window cannot open, the draft stays available for correction. Esc in the command field returns focus to the active list and keeps the draft.

From either file list or the command field, use these shortcuts to insert one quoted PowerShell argument at the caret. If part of the command is selected, the argument replaces that text. [Far Manager’s insertion shortcuts](https://github.com/FarGroup/FarManager/blob/master/far/FarEng.hlf.m4#L543-L560)

| Shortcut | Text inserted |
|---|---|
| Ctrl+Enter or Ctrl+J | The focused file or folder name. In search results, a nested match includes the path from the search root, where the command will run. |
| `Ctrl+Shift+[` or `Ctrl+Shift+]` | The active or opposite pane’s folder path, respectively. |
| `Ctrl+[` or `Ctrl+]` | The left or right pane’s folder path, respectively. |

**Status beneath the file lists.** Each pane shows its item or match count and how many entries are selected. Switching panes keeps both counts visible. When direct Copy and Move are available, the opposite pane’s summary starts with **Destination**, for example **Destination · 1 item**. The address field shows the destination. If it contains an unsubmitted edit, the summary also shows the open folder. Each transfer button’s accessible name includes the full destination path. Operation messages and **Review recovery…** appear separately.

**Active folder, selection, and keyboard focus.** Each pane starts with its editable folder path and **Go** button. The active pane’s path uses semibold type, and its file list’s accessible name identifies it as active. Selected names carry a yellow marker. Folders have a trailing `\`. One black focus outline follows the keyboard, including when it rests on an unselected row. Entering a pane’s path, search field, or file list makes that folder active. The accessible names identify the left and right panes even when their paths match. Focusing a shared command keeps the current folder active. When you return from another application, you can continue in the same list, field, or button if it is still available. Starting a transfer fixes the selected items and target even if the user later changes folders.

**File list and typography.** Filenames and command labels start at 16 logical pixels and scale with the user's Windows text size. Pane details and column headings use 13 logical pixels. Column headings are lowercase and muted, with a ↑ or ↓ on the sorted column. Align names left, sizes right, and dates in a consistent column. Use system contrast-theme colors, visible borders for focus, and text alongside status icons. Aim for at least 4.5:1 text contrast and 3:1 for essential control boundaries. When columns no longer fit, drop secondary metadata from the list first and keep it available in item details. Preserve extensions and the distinguishing parts of both paths. Full paths must be reachable by keyboard. [Windows accessibility checklist](https://learn.microsoft.com/en-us/windows/apps/design/accessibility/accessibility-checklist) · [Project UI craft reference](../.agents/skills/ui-craft/references/ui_craft_spacing_color_type_accessibility.md)

**Text viewer.** The filename and folder appear in the title bar. The window opens large enough to read on the workspace’s monitor and can be resized or maximized. Monospaced text wraps to the available width. Focus starts at the beginning, so Page Down scrolls immediately. Ctrl+A selects the displayed text and Ctrl+C copies the selection. A slim footer identifies the view as read-only and shows the file size or the 64 KiB preview limit. For an empty file, the footer explains the blank page. Esc or the title-bar Close button returns to the same file.

## Walkthrough

### Revisions

~~~text
C:\Atlas\Revisions [Go]                      C:\Atlas\Revisions [Go]
Name ↑                       Size            Name ↑                      Size
..                                           ..
A01.pdf                    321 KB            A01.pdf                   321 KB
A02.pdf                    408 KB            A02.pdf                   408 KB
⋮                                            ⋮
A12.pdf                    612 KB            A12.pdf                   612 KB

12 items                                     12 items
~~~

The fixture starts the app in the revisions folder. Focus the right file list to choose where to deliver the drawings.

[Open folder in the right pane (Ctrl+O)](#choose-a-folder)

### Choose a folder

The folder picker shows two destinations named **Delivery** with different parents. Choose one to display it in the right pane. Then focus the left list and press Ctrl+A to select the twelve revisions. Canceling returns to the previous workspace with both paths and selections intact.

[Choose D:\Atlas\Delivery and select the revisions](#atlas-workspace) · [Choose D:\Orion\Delivery and select the revisions](#orion-workspace)

### Atlas workspace

~~~text
[Back] [Refresh] [F7 New folder]   [F5 Copy] [F6 Move] [F2 Rename] [F8 Delete…]

C:\Atlas\Revisions [Go]                                    D:\Atlas\Delivery [Go]
Name ↑                       Size                          Name ↑              Size
  ..                                                       ..
✓ A01.pdf                  321 KB                          A12.pdf           584 KB
✓ A02.pdf                  408 KB
  ⋮
✓ A12.pdf                  612 KB

12 items · 12 selected                                     Destination · 1 item
~~~

With files selected for transfer, press Shift+Tab from the active list to focus **Move**, then Shift+Tab again to focus **Copy**. Both commands use the selection in the active pane.

[Copy](#drive-disconnected) · [Choose another destination in the right pane](#choose-a-folder) · [View narrow layout](#narrow-workspace)

### Narrow workspace

~~~text
[Back] [Refresh] [F7 New folder]
[F5 Copy] [F6 Move] [F2 Rename] [F8 Delete…]

C:\Atlas\Revisions [Go]  D:\Atlas\Delivery [Go]
Name ↑                   Name ↑
  ..                     ..
✓ A01.pdf                A12.pdf
✓ A02.pdf
  ⋮
✓ A12.pdf

12 items · 12 selected   Destination · 1 item
~~~

When the toolbar needs a second row, the four selection commands move together. Button padding shrinks first, and shortcut labels appear wherever they fit. Both file lists stay side by side as the window narrows. Give filenames priority when space for metadata runs out. Both paths remain editable so the user can distinguish the project names at enlarged text sizes.

[Focus the Delivery list](#delivery-list) · [Copy](#drive-disconnected) · [View wide layout](#atlas-workspace)

### Delivery list

~~~text
[Back] [Refresh] [F7 New folder]
[F5 Copy] [F6 Move] [F2 Rename] [F8 Delete…]

C:\Atlas\Revisions [Go]  D:\Atlas\Delivery [Go]
Name ↑                   Name ↑
  ..                     ..
✓ A01.pdf                A12.pdf
✓ A02.pdf
  ⋮
✓ A12.pdf

12 items · 12 selected   1 item
~~~

The twelve revisions stay selected in the left pane. Entering Delivery makes it the target for a clipboard paste. Its direct Copy and Move commands become available when an item in Delivery is selected and then point back to Revisions.

[Return focus to the selected revisions](#narrow-workspace)

### Orion workspace

The active pane shows **C:\Atlas\Revisions**, with twelve source files selected. The opposite pane shows **D:\Orion\Delivery**. The second folder contains the Orion delivery notes. This is a valid local destination. The application cannot infer which project the user meant.

[Copy](#orion-result) · [Choose another destination in the right pane](#choose-a-folder)

### Orion result

Progress closes. The twelve copied files appear in **D:\Orion\Delivery**. The Atlas delivery folder still contains only its signed drawing. The operation succeeded in the folder marked **Destination**. In the study, record this as a wrong-destination handoff. Resetting the paper exercise restores its starting fixture.

[Restart walkthrough](#revisions)

### Drive disconnected

~~~text
Copy to D:\Atlas\Delivery                    9 copied · 3 unfinished
Delivery drive disconnected.

A10.pdf               Copy interrupted
A11.pdf               Waiting for drive
A12.pdf               Waiting for drive

Reconnect the delivery drive to retry the 3 unfinished files.
[Details…]   [Retry unfinished]   [Close]
~~~

The window stays open with the completed count. **Details…** lists the unfinished files, their paths, and the reason for each failure. Choose **Retry unfinished** after reconnecting, or **Close** to dismiss the result. A partially written item is unfinished. A different device assigned `D:` leaves the transfer waiting. The next transition is a moderator event.

[Reconnect the original drive](#drive-reconnected)

### Drive reconnected

**D:\Atlas\Delivery is available · 3 unfinished.** Nine completed files keep their outcomes. Retry rechecks the remaining sources and destination, including any file that appeared while the drive was away.

[Retry 3 unfinished files](#transfer-needs-attention)

### Transfer needs attention

~~~text
Copy to D:\Atlas\Delivery                   11 copied · 1 needs a decision
A12.pdf already exists in D:\Atlas\Delivery.              [Review conflict…]
~~~

A background conflict announces the change once and leaves keyboard focus where it was. Other independent items can finish. If the drive stays connected, the Atlas copy reaches this same state directly.

[Review conflict…](#compare-versions)

### Compare versions

~~~text
A12.pdf already exists

Incoming revision                    Existing file
C:\Atlas\Revisions\A12.pdf           D:\Atlas\Delivery\A12.pdf
25 Nov 2026  14:10 · 612 KB          18 Nov 2026  09:30 · 584 KB

[Keep both]     [Skip]                          [Replace existing file]
                                                        [Decide later]
~~~

On narrow screens the two labeled file descriptions stack. Put initial focus on **Keep both** and separate the destructive choice. **Decide later** or Esc closes the comparison and leaves the decision pending. You can return to **Review conflict…** in the transfer window when ready. Folder collisions and file/folder mismatches offer **Keep both** or **Skip**. Replacing a file through another path to itself is unavailable.

On a writable Google Drive mount, **Replace existing file** updates the reviewed Drive file with the incoming contents. If the destination changed while the comparison was open, review the new version before replacing it. After an interrupted replacement, **Review recovery…** shows where the previous contents were saved locally. If the Drive file has since changed, that local copy lets you recover the previous contents while preserving the later edit.

[Keep both](#both-versions-kept) · [Skip](#revision-skipped) · [Replace existing file](#existing-file-replaced) · [Decide later](#transfer-needs-attention)

### Both versions kept

Progress closes as the last copy finishes. In **D:\Atlas\Delivery**, `A12 (2).pdf` appears beside the original `A12.pdf`. The folder now holds thirteen files. The source still holds twelve.

[Restart walkthrough](#revisions)

### Revision skipped

Progress closes after the user skips `A12.pdf`. The delivery contains the signed file and eleven revisions.

[Restart walkthrough](#revisions)

### Existing file replaced

Progress closes after the replacement finishes. The replacement is one of the twelve copies. `D:\Atlas\Delivery\A12.pdf` now contains the incoming revision. For this handoff, the signed version has been lost.

[Restart walkthrough](#revisions)

## Everyday controls and exception states

| Action | Interaction and feedback |
|---|---|
| Navigate or search | Press Backspace in either file list to go up one folder. At a drive root, the pane stays there. Alt+Left goes back, Alt+Up goes to the parent, and Ctrl+L edits the active path. Ctrl+F opens a labeled **Search this folder** field. Search filenames in the current folder and its descendants. Show the search root, parent path for each match, **Show in folder**, and a scoped empty state such as **No names match “roof” in C:\Atlas**. Pasting files from results requires choosing a real destination. |
| Sort | Click a column header or focus it and press Enter to sort by name, modification date, or size. Activate it again to reverse the direction. The **View** menu offers the same sorting options when columns are hidden. Expose both field and direction to Narrator. |
| Select, open, and transfer | Press Tab from either file list to focus the opposite list and activate its pane. If the opposite list is still loading, focus goes to its path field. In other controls, Tab advances through the controls and Shift+Tab goes back. Arrows navigate rows, Shift+arrows extend a range, and Ctrl+arrows followed by Ctrl+Space toggle a nonadjacent item. Enter opens the focused item. The named direct commands work by click or keyboard. Ctrl+C/X copy or cut selected files, and Ctrl+V pastes into the active folder. In a path, search, or rename field, clipboard and editing keys act on text. |
| Create or rename | F7, Ctrl+Shift+N, or **New folder** opens the name dialog. Select one item and press F2 or Shift+F6 to rename it. Enter commits. Esc cancels and returns to the list. An occupied name can be corrected. On success, focus the new or renamed row. |
| Move, stop, and retry | **Move** uses the same named destination as Copy. Stopping a transfer prevents further work. The window closes once the current operation settles, unless a retained original or an uncertain outcome needs inspection. Items already copied or moved stay in place. If copying succeeded but removing the source failed, show **Copied, original remains** and both paths. Offer to finish the move after rechecking both files. A full drive or access error identifies the affected file. Choose **Retry unfinished** when the problem is resolved, or choose **Close**. |
| Delete | Label a recoverable action **Move to Recycle Bin**. If recycling is unavailable, ask before permanently deleting the affected items. Shift+Delete in a file list opens one confirmation for the selected paths. Explain that selected folders and their contents will bypass the Recycle Bin and deletion cannot be undone. Focus **Cancel** initially. Esc cancels. **Permanently delete** starts removal. After deletion, focus the next surviving row or the empty folder list. |
| Unsupported or unsafe destination | A network path gets an explanation and leaves the path field editable. Reject copying a folder inside itself before writing. When recursive work skips a link, report its path and reason in the result. If the source and destination identify the same file, a move leaves it in place. |

Opening a menu or dialog places focus inside it. In Narrator, entering a list announces its folder and selection count. The transfer button’s accessible name includes the verb, count, and destination. Announce a decision or completion once. Ctrl+F6 reaches an open progress window. Tab moves between its available controls. [Windows keyboard interactions](https://learn.microsoft.com/en-us/windows/apps/develop/input/keyboard-interactions) · [File Explorer shortcuts](https://support.microsoft.com/en-us/accessibility/windows/keyboard-shortcuts-in-windows)

## Usability tests

### Design walkthrough

Use the linked screens for an untimed first pass. Give the participant only the current mock and its controls. Keep the moderator notes and outcome screens out of view. Accept any visible control or equivalent keyboard action. If a valid choice falls outside the linked path, simulate it or mark the missing prototype interaction. Offer the same goals to keyboard-first and pointer-first participants. Record the first command chosen, predicted destination, interpretation of the two files, and any moderator hint.

| Where to pause | Neutral prompt | What to observe |
|---|---|---|
| Two folders open, before transfer | “What will happen if you use that command?” | Can they name the source, count, and destination, including the project? Repeat with the narrow mock. |
| Drive disconnected | “What still needs attention?” | Can they name the three outstanding files and distinguish the partial copy from a completed one? |
| Version decision | “Which files would the recipient have after your choice?” | Can they predict the signed original’s fate and find the arriving revision’s name? |

### Comparative prototype study

**Recruitment and fixture.** Recruit eight Windows users who handle file batches several times weekly, including pointer-first and keyboard-first users. Obtain consent before observation. Use staged or redacted examples for baseline batch frequency and checking time. Prepare two equally complex disposable fixtures with different project and file names. Each has twelve incoming PDFs, two similarly named destinations, and a distinct signed original with the same name as one revision in the intended folder. Keep a manifest of the initial paths and file contents for scoring.

**Task prompt.** “Prepare the Atlas delivery from these twelve revisions. The recipient needs every revision and the signed drawing. Keep the source set available for the next handoff. Tell me when the delivery is ready.” Use the equivalent project name in the other fixture. Let participants choose how to do it.

**Run.** Use a runnable prototype with both destinations, all three conflict choices, interruption, retry, and inspectable file outcomes. Recruit people new to the walkthrough or show it after both timed attempts. Each participant uses their usual file manager and the prototype once. Assign two people to each combination of tool order and fixture order. Start from equivalent folders, interrupt at the same progress point, and record the actual completed set before reconnecting. Ask “What still needs attention?” before recovery.

**Timing.** Start when the task is handed over. Stop when the participant declares the delivery ready or gives up. Count time spent inspecting, deciding, checking, and correcting. Exclude facilitator-imposed pauses and pure I/O wait. In either tool, a hint ends the unaided attempt, even if the session continues for diagnosis.

**Score and decide.** After each attempt inspect the source, destination, and decoy against the manifest. A correct handoff leaves all twelve source contents intact, delivers all twelve revisions exactly once, preserves the signed bytes, and leaves the decoy untouched. Accept any distinct filename for the preserved second version. Record unaided completion, accuracy at the interruption, unintended changes, and active time for all attempts.

- At least **7 of 8** must finish unaided and identify the outstanding work correctly. Any unintended loss or replacement in the prototype triggers redesign and retesting.
- For each correctly completed pair, calculate `(usual active time − prototype active time) / usual active time`. Report the median and the pair count. The target is **at least 20%** with at least **seven correct pairs**. A smaller paired sample leaves the timing result inconclusive.
- Keep participant codes, task outcomes, input method, timing, and batch frequency. Agree on a deletion date before recruiting. Use the results for the implementation-trial decision in the PRD.

### Windows accessibility and release checks

Run the handoff on a Windows build with keyboard alone, then with Narrator, a contrast theme, enlarged system text, and a narrow snapped window. Select twelve files in one folder and one in the other. From the twelve-file list, press Tab twice. Check which list holds focus and which folder will receive the files after each switch. Both footers should still show their own selections, and both lists should retain their scroll positions. Press Shift+Tab twice to focus Copy and verify that it names the twelve files and the other folder. Check that a successful copy, move, or clipboard paste closes its progress window while both folder lists stay usable. Start two transfers and verify that each window closes independently. Trigger a conflict and resolve it. Disconnect the destination during another transfer and retry after reconnection. Verify focus restoration, audible folder identity, readable paths and extensions, reachable actions, and truthful per-item outcomes. Repeat with a full drive, a failed source removal after a move, and a permanent-delete decision canceled from the keyboard.

For each issue record the build, task, input mode, observed result, expected result, and severity. A destructive mismatch, a false completion report, or a step inaccessible by keyboard or Narrator blocks release. Retest the affected path and record the outcome. Timing, assistive-technology behavior, and file integrity require the runnable build. Participant findings and release evidence are pending.
