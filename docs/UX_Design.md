# 4. UX design

**Absolute Commander for Windows** · Desktop workspace and proposed usability study · Participant sessions pending

A coordinator is delivering twelve revised drawings. Two projects have a folder called `Delivery`. One already holds a signed drawing. The workspace should answer three questions as the coordinator works. *Where am I sending these files? Which version am I keeping? What still needs my attention?* [Product vision](Vision.md) · [Product requirements](Product-Requirements.md) · [Walkthrough](#revisions)

## Implemented desktop workspace

Each pane owns a location, cursor, selection, sort order and scroll position. The **active pane** supplies the files for F5 Copy and F6 Move. When either command is available, a directional arrow leads to the **Destination** in the opposite pane. The PowerShell prompt shows the active folder. Ctrl+V instead pastes into the active folder. Starting a transfer fixes the paths for that operation even if either pane changes later.

On first launch, both panes show the Windows profile folder with the left active. To change one location, click its path or press Ctrl+L, then enter a folder and press Enter or **Go**. Esc discards the edit. **File → Open folder…** (Ctrl+O) opens the Windows folder picker. Canceling keeps both locations. Hidden folders such as `AppData` appear in the lists and picker.

## Workspace and interaction rules

### Cursor and marks

**Commander selection** is on by default. Arrows, Home, End, Page Up, Page Down or a click move the cursor without losing marks. The cursor identifies the row for Enter, double-click, F3 View, F4 Edit, Alt+Enter details and Ctrl+Q quick view. Copy, move, cut, rename and delete use the marked set. With no marks, they use the file or folder under the cursor. Rename requires exactly one item.

| In a file list | Result |
|---|---|
| Insert / Space | Toggle a mark and advance / toggle in place. A click in the left margin or Ctrl+click also toggles a mark. |
| Shift+arrows or Shift+click | Add the range to the marks. |
| Ctrl+A / Esc | Mark every entry / clear marks. Close any active preview or search first. |
| Num + / Num − | Mark or unmark files by mask, such as `*.pdf` or `A0?.pdf`. The **Edit** menu also offers both commands. |
| Num * | Invert marks across the list. |
| Tab | Activate the opposite list, or its path field while it loads. Each pane keeps its marks. |
| Shift+Tab | With the function keys visible and Move enabled, focus Move. Shift+Tab again reaches Copy. |

Turn off **Options → Commander selection** for Windows list selection. In this mode, Shift extends a selection and Ctrl+Space toggles the focused row. Batch commands require selected entries. Clipboard and editing keys in text fields operate on text. Returning from a dialog or another application should restore the previous control if available. Holding Enter through a folder change or fast-find confirmation must never open the newly focused file.

### Panel layout and function keys

- **Header.** The active path and current row share a teal accent. A check mark identifies marked rows, with an amber background away from the cursor. A focus border follows the keyboard. A small edge marker identifies the inactive cursor. When a direct transfer is possible, an arrow marks the opposite path. The destination label also appears in the summary when space is tight. Back and Up give way to the path first. Click the header or press Ctrl+L to see and edit the full path.
- **List.** Segoe UI starts at 15 logical pixels, with heavier folder names and smaller secondary labels. Sizes align right. When a pane shrinks, the time disappears before the date, then the date before the size. Long names keep their tails and extensions where space permits. Search results reserve a column for the parent folder. Alt+Enter opens item details. Click a heading to sort, then click again to reverse. **View** also offers name, date, size and reverse direction, including when a column is hidden.
- **Footer.** Below each list, the cursor name sits above item or match counts, marked count and the combined size of marked files. Marked folders count separately without scanning their contents. Free space appears when available and room permits. Loading, inaccessible entries, an empty folder and browse-only access have distinct messages.
- **Function keys.** A clickable strip below PowerShell runs from F1 Help to F10 Exit. F9 reaches the Windows menus. F4 opens the Windows editor registered for the file. Holding Shift changes F6 to Rename, Alt exposes the two drive pickers and Ctrl changes F6 to Transfers. A narrow window keeps the panes side by side and wraps the strip into two rows of five. Ctrl+B hides or restores it. Keyboard shortcuts work with the strip hidden.

The workspace scales with monitor DPI and Windows text size. Windows contrast themes use system colors and native controls. Check for at least 4.5:1 text contrast and 3:1 for essential boundaries. Verify pane identity, cursor and selection without relying on color. [Windows accessibility checklist](https://learn.microsoft.com/en-us/windows/apps/design/accessibility/accessibility-checklist) · [Project UI craft reference](../.agents/skills/ui-craft/references/ui_craft_spacing_color_type_accessibility.md)

### Navigation and finding files

The first row receives the cursor when the folder is ready, unless there is a position to restore. Loading must leave focus in whichever control the user chose meanwhile. Below a drive root, `..` comes first in every sort, even in an empty folder. It never counts as a file or a mark. Enter or double-click opens the parent and points to the folder just left. Drive roots and search results omit `..`. Opening a document uses its Windows association.

| Goal | Interaction |
|---|---|
| Go up, back or refresh | Backspace or Alt+Up goes up, Alt+Left goes back and Ctrl+R refreshes. Refresh and sort recover surviving marks and the cursor by path, keeping the cursor visible. |
| Switch drives | Alt+F1 opens the left drive menu and Alt+F2 the right. The current drive is checked. Choose a letter or use arrows and Enter to open the root. Esc cancels. |
| Open the root or mirror a location | `Ctrl+\` or Alt+Home opens the drive root. `Ctrl+Shift+\` opens the same folder opposite and keeps focus in the source. Both use the search root when viewing results. Tab and Alt+Left can undo a change in the other pane. |
| Swap pane contents | Ctrl+U keeps focus on the same side. Each folder takes its selection, scroll position, search results and history with it. |
| Jump to a known prefix | Ctrl+Shift+F, or Alt+typing when the first key is available, opens **Fast find** in the current list. Type the beginning of a name. Up and Down cycle matches. Ctrl+Enter advances, Ctrl+Shift+Enter goes back. Enter keeps the cursor without opening the item. Esc restores its starting point. **No match** leaves the query editable. Alt menu shortcuts and Alt+P keep their usual actions. |
| Find names below a folder | Ctrl+F or **Find** opens a search field. Enter searches this folder and its descendants. Results show each match’s parent. **View → Show in folder** takes the cursor to that item. Esc exits results and restores the original list, marks and position. A results list cannot receive a paste or direct transfer. |

### Workspace preferences

Drag the divider or use Ctrl+Left / Right in a list. Ctrl+Num 5 restores equal widths. **Options** offers light and dark workspaces, a blue accent, compact or roomier rows, monospaced filenames, larger or smaller filenames and independent Size and Modified columns in the active pane. **Reset appearance** restores visual defaults and equal widths.

Ctrl+D opens **Folder pairs**. Pin or unpin the current pair or choose a numbered entry to reopen both folders. The menu holds up to ten pairs, with pinned pairs first. If either location is unavailable, the pair stays unopened. **Restore workspace on launch** remembers the last folders, active side, sort orders and available folder cursors on an ordinary launch. Explicit startup paths take priority. Turning restoration off drops unpinned pairs and keeps pinned pairs and appearance settings. Marks and search results stay out of the saved session.

### Previews and text viewer

Press Ctrl+Q in a list to cover the opposite list with a preview. The target path and summary remain visible. Move the source cursor to update the preview without giving up the keyboard or changing marks. Ctrl+Page Up / Down changes PDF pages or scrolls text. Ctrl+Q, Esc or activating the other pane restores its list.

Quick view reads local text and Markdown, supported images and PDF pages. It limits text to the first 64 KiB, media input to 16 MiB and source images to 32 megapixels. Markdown formatting includes headings, bold text, bullets and code blocks. Links, unavailable items, unsupported formats and oversized inputs get an explanation. No external viewer starts automatically.

**F3 View** opens a separate text viewer. The filename and folder appear in the title bar. The window opens large enough to read on the workspace’s monitor and can be resized or maximized. Monospaced text wraps to the available width. Focus starts at the beginning, so Page Down scrolls immediately. Ctrl+A selects the displayed text and Ctrl+C copies the selection. A slim footer identifies the view as read-only and shows the file size or the 64 KiB preview limit. For an empty file, the footer explains the blank page. Esc or the title-bar Close button returns to the same file.

### PowerShell command line

Start typing in either file list to enter a command in the field below the panes. The first character appears at the caret. The monospaced prompt follows the active pane, including the root of a recursive search. Alt+P also focuses the field. Enter or **Run** opens Windows PowerShell in the active pane’s folder and clears the field. If the window cannot open, the draft stays available for correction.

As you type, matching commands from earlier launches appear above the field, most recent first. Use Down or Up to highlight a command and Enter to put it in the field, or click the command. You can edit it before pressing Enter to run it. Esc closes the matches and keeps what you typed. With the matches closed, Esc returns to the active list and keeps the draft.

From either file list or the command field, use these shortcuts to insert one quoted PowerShell argument at the caret. If part of the command is selected, the argument replaces that text. [Far Manager’s insertion shortcuts](https://github.com/FarGroup/FarManager/blob/master/far/FarEng.hlf.m4#L543-L560)

| Shortcut | Text inserted |
|---|---|
| Ctrl+Enter or Ctrl+J | The focused file or folder name. In search results, a nested match includes the path from the search root, where the command will run. |
| `Ctrl+Shift+[` or `Ctrl+Shift+]` | The active or opposite pane’s folder path, respectively. |
| `Ctrl+[` or `Ctrl+]` | The left or right pane’s folder path, respectively. |

### Transfer feedback

F5, F6 and clipboard pastes run while both panes remain usable. A quick success skips the progress window. Longer operations show the destination, current file, bytes and percentage when available, verification and counts by outcome. Ctrl+F6 cycles between the workspace and visible progress windows. Ctrl+Shift+F6 goes backwards. A decision brings up the progress window without taking focus. A single remaining name conflict expands inside it. **Review conflict…** opens the comparison when a decision has been deferred or other work is pending.

After completion or deliberate skips, the progress window closes and affected lists refresh. The receiving folder shows how many items arrived. A result above PowerShell gives counts, destination and the actual new name after **Keep both**. **Details…** shows per-item outcomes and both paths, with paging through recent transfers in this session. **Reveal** focuses an arrival, preferring a renamed file. **Dismiss** removes the newest result. A skipped file alone never offers Reveal. A stopped transfer identifies itself as stopped.

If the destination cannot keep a file’s Windows download mark, the progress window offers **Review mark…**. The dialog shows the source and destination and explains that Windows may no longer warn when opening the transferred file. **Copy without mark** keeps the marked original. **Move without mark** removes the original after verification. **Skip** leaves the file in place. Focus starts on **Decide later** and Esc also leaves the decision pending.

## Walkthrough

These linked screens form a paper exercise. A moderator can present one screen at a time and advance it when someone points to a control or names a key. All paths, dates, sizes and files are fictional. The mocks abbreviate unchanged controls. `›` indicates the active cursor and `✓` a mark. A marked cursor keeps its check and gains the focus border.

### Revisions

~~~text
File    Edit    View    Go    Options    Help

← ↑  C:\Atlas\Revisions       Find  │ ← ↑  C:\Atlas\Revisions       Find
    Name ↑                    Size  │     Name ↑                    Size
› ↰ ..                              │   ↰ ..
    A01.pdf               321.0 KB  │     A01.pdf               321.0 KB
    A02.pdf               408.0 KB  │     A02.pdf               408.0 KB
    ⋮                               │     ⋮
    A12.pdf               612.0 KB  │     A12.pdf               612.0 KB
..                                  │ ..
12 items                            │ 12 items

PS C:\Atlas\Revisions>                                             [Run]
F1 Help   F2 Rename   F3 View   F4 Edit   F5 Copy
F6 Move   F7 Folder   F8 Delete F9 Menu   F10 Exit
~~~

The fixture opens both panes in Revisions. Press Tab to activate the right pane and choose where to deliver the drawings.

[Open folder in the right pane (Ctrl+O)](#choose-a-folder)

### Choose a folder

The picker shows two folders named **Delivery** under different projects. Choose one, press Tab to return to the left list and press Ctrl+A to mark all twelve revisions. Canceling keeps both locations and mark sets.

[Choose D:\Atlas\Delivery and mark the revisions](#atlas-workspace) · [Choose D:\Orion\Delivery and mark the revisions](#orion-workspace)

### Atlas workspace

~~~text
← ↑  C:\Atlas\Revisions                      Find  │ ← ↑  D:\Atlas\Delivery          → Destination  Find
    Name ↑           Modified                Size  │     Name ↑           Modified                 Size
› ↰ ..                                             │   ↰ ..
✓   A01.pdf          25 Nov 2026  14:01  321.0 KB  │     A12.pdf          18 Nov 2026  09:30   584.0 KB
✓   A02.pdf          25 Nov 2026  14:02  408.0 KB  │
    ⋮                                              │
✓   A12.pdf          25 Nov 2026  14:10  612.0 KB  │
..                                                 │ ..
12 items · 12 marked · 5.2 MB          96.00 GB free │ 1 item                                20.00 GB free

PS C:\Atlas\Revisions>                                                                             [Run]
F1 Help   F2 Rename   F3 View   F4 Edit   F5 Copy →   F6 Move →   F7 Folder   F8 Delete   F9 Menu   F10 Exit
~~~

The cursor can remain on `..`. The twelve checks determine the batch. F5 sends those files to **D:\Atlas\Delivery**. To inspect the target with the keyboard, Shift+Tab reaches Move and Shift+Tab again reaches Copy. The accessible names include the item count and full destination.

[F5 Copy](#drive-disconnected) · [Choose another destination in the right pane](#choose-a-folder) · [View narrow layout](#narrow-workspace)

### Narrow workspace

~~~text
C:\Atlas\Revisions  Find │ D:\Atlas\Delivery → Find
    Name ↑               │     Name ↑
› ↰ ..                   │   ↰ ..
✓   A01.pdf              │     A12.pdf
✓   A02.pdf              │
    ⋮                    │
✓   A12.pdf              │
..                       │ ..
12 items · 12 marked     │ Destination · 1 item
5.2 MB                   │

PS C:\Atlas\Revisions>                       [Run]
F1 Help   F2 Rename   F3 View   F4 Edit   F5 Copy
F6 Move   F7 Folder   F8 Delete F9 Menu   F10 Exit
~~~

The pane summaries can wrap. The path, cursor name, marked count and direction remain available when there is no room for free space or metadata. Ctrl+L shows the full editable path.

[Tab to the Delivery list](#delivery-list) · [F5 Copy](#drive-disconnected) · [View wide layout](#atlas-workspace)

### Delivery list

~~~text
C:\Atlas\Revisions  Find │ D:\Atlas\Delivery   Find
    Name ↑               │     Name ↑
  ↰ ..                   │ › ↰ ..
✓   A01.pdf              │     A12.pdf
✓   A02.pdf              │
    ⋮                    │
✓   A12.pdf              │
..                       │ ..
12 items · 12 marked     │ 1 item
5.2 MB                   │

PS D:\Atlas\Delivery>                        [Run]
F1 Help   F2 Rename   F3 View   F4 Edit   F5 Copy
F6 Move   F7 Folder   F8 Delete F9 Menu   F10 Exit
~~~

The twelve left marks stay intact. The right pane now receives clipboard pastes. With no marks and its cursor on `..`, F5 and F6 are disabled. Press Down to point at the signed `A12.pdf`. The direction reverses and **C:\Atlas\Revisions** becomes the direct destination. Tab returns to the twelve marked files.

[Return focus to the marked revisions](#narrow-workspace)

### Orion workspace

The left pane still has twelve marked files. The right header now reads **D:\Orion\Delivery → Destination**. That folder contains Orion delivery notes. It is a valid local destination. The application cannot infer which project the coordinator meant.

[F5 Copy](#orion-result) · [Choose another destination in the right pane](#choose-a-folder)

### Orion result

~~~text
12 copied · D:\Orion\Delivery                      [Details…] [Reveal] [Dismiss]
~~~

The signed drawing is still the only file in Atlas Delivery. Record this as a wrong-destination handoff. Resetting the paper exercise restores its starting fixture.

[Restart walkthrough](#revisions)

### Drive disconnected

~~~text
Copying files
To D:\Atlas\Delivery
Couldn’t finish transferring A10.pdf
9 copied · 3 unfinished
[Details…]   [Retry unfinished]   [Close]
~~~

In this scenario the moderator disconnects the drive during `A10.pdf`. **Details…** identifies the partial copy and the remaining files, `A11.pdf` and `A12.pdf`, with paths and reasons. A partial write is unfinished. Close dismisses the progress window. Keep it open to retry.

[Reconnect the original drive](#drive-reconnected)

### Drive reconnected

Reconnect the original destination before choosing **Retry unfinished**. The nine copies keep their outcomes. Retry rechecks the remaining sources and destination, including any file that appeared while the drive was away. Reusing the same drive letter for a different device cannot authorize the retry.

[Retry three unfinished files](#compare-versions)

### Transfer needs attention

~~~text
Copying files
To D:\Atlas\Delivery
A name is already in use: A12.pdf
11 copied · 1 needs a decision
[Review conflict…]                                      [Stop]
~~~

This is the deferred state after **Decide later**. The original decision remains available. Other independent items can finish while a conflict waits. Ctrl+F6 reaches the progress window from the workspace.

[Review conflict…](#compare-versions)

### Compare versions

~~~text
A12.pdf already exists
11 copied · 1 needs a decision

Incoming · 612.0 KB · 25 Nov 2026  14:10 · newer, larger
C:\Atlas\Revisions\A12.pdf

Existing · 584.0 KB · 18 Nov 2026  09:30
D:\Atlas\Delivery\A12.pdf

Keep both will try A12 (2).pdf. The final name may change.
[Keep both]   [Skip]   [Decide later]      [Replace existing file]
~~~

When one name conflict remains, this comparison appears in the progress window without moving focus out of the workspace. On entering the comparison, **Keep both** receives focus. **Decide later** or Esc leaves the decision pending. Compare both paths, sizes and dates. The suggested name is provisional. Folder collisions and file/folder mismatches offer **Keep both** or **Skip**. Replacing a file through another path to itself is unavailable.

On a writable Google Drive mount, **Replace existing file** updates the reviewed Drive file with the incoming contents. If the destination changed while the comparison was open, review the new version before replacing it. After an interrupted replacement, **Review recovery…** shows where the previous contents were saved locally. If the Drive file has since changed, that local copy lets you recover the previous contents while preserving the later edit.

[Keep both](#both-versions-kept) · [Skip](#revision-skipped) · [Replace existing file](#existing-file-replaced) · [Decide later](#transfer-needs-attention)

### Both versions kept

~~~text
12 copied · Kept as A12 (2).pdf · D:\Atlas\Delivery     [Details…] [Reveal] [Dismiss]
~~~

**Reveal** focuses `A12 (2).pdf` beside the original signed `A12.pdf`. The destination now holds thirteen files. All twelve sources remain intact.

[Restart walkthrough](#revisions)

### Revision skipped

~~~text
11 copied · 1 skipped · D:\Atlas\Delivery              [Details…] [Reveal] [Dismiss]
~~~

The delivery contains the signed file and eleven revisions. **Details…** identifies the skipped revision. Reveal points to a file that arrived.

[Restart walkthrough](#revisions)

### Existing file replaced

~~~text
12 copied · D:\Atlas\Delivery                         [Details…] [Reveal] [Dismiss]
~~~

`D:\Atlas\Delivery\A12.pdf` now contains the incoming revision. For this handoff, the signed version has been lost. The copy count alone cannot establish that the delivery is correct.

[Restart walkthrough](#revisions)

## Everyday controls and exception states

| Action | Interaction and feedback |
|---|---|
| Clipboard | Ctrl+C copies files, Ctrl+X cuts and Ctrl+V pastes into the active folder. A writable mounted Google Drive folder can participate on either side. An attempted operation reports provider permission errors. |
| Create or rename | F7 or Ctrl+Shift+N opens **New folder**. F2 or Shift+F6 renames one item. Enter commits. Esc cancels. An occupied or invalid name returns to the editor with the attempted name intact. On success the cursor moves to the new or renamed row. |
| Move, stop and retry | **Stop** requests a halt. Completed items stay in place. A retained original or uncertain outcome needs inspection. If source removal failed after copying, **Copied, original remains** identifies the affected item. **Finish move…** asks before rechecking both files and removing the original. For a full disk or access error, inspect **Details…**, correct the problem and choose **Retry unfinished**. |
| Delete | F8 or Delete requests recycling where available. If recycling is unavailable, confirm before permanent deletion. Shift+Delete opens one confirmation for the affected paths. It explains that folders and contents bypass the Recycle Bin and cannot be recovered through it. **Cancel** starts focused. Esc cancels. **Permanently delete** starts removal. |
| Unsupported or unsafe destination | A network path gets an explanation and leaves the path field editable. Reject copying a folder inside itself before writing. When recursive work skips a link, report its path and reason. A move onto the same file leaves it in place. |

An ordinary FAT32 disk shows **Browse only** in the pane’s item summary and accessible list name. Folder navigation, search, and opening files remain available. File-changing controls and transfers involving this pane are disabled.

When deleting a large folder, **Delete progress** opens without moving focus from the workspace. Delete and F8 show the current path and number checked during **Checking files and folders…**, then the number processed out of the total. After Shift+Delete is confirmed, the window shows the current path and a running count as items are permanently deleted. **Stop**, Esc, or closing the progress window requests a stop. The window closes when the worker finishes. Each removed link or junction counts as one item, even if it points to a folder or its target is missing. Its target stays in place. If an offline folder cannot be checked for children, permanent deletion still needs confirmation and Windows can refuse to remove the folder if it contains files. The workspace reports the outcome, and any errors open in a scrollable list with the affected paths.

Opening a menu or dialog places focus inside it. In Narrator, check the side, active folder and selection count on entry and the verb, count and destination of transfer commands. Check that each decision or completion is announced once. Tab moves through available controls in progress windows. [Windows keyboard interactions](https://learn.microsoft.com/en-us/windows/apps/develop/input/keyboard-interactions) · [File Explorer shortcuts](https://support.microsoft.com/en-us/accessibility/windows/keyboard-shortcuts-in-windows)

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

Run the handoff with the keyboard alone, then with Narrator, a contrast theme, enlarged system text and a narrow snapped window.

- Mark twelve files on one side and one on the other. Press Tab twice. Check the cursor, marks, scroll positions, prompt and transfer direction after each switch. Shift+Tab twice should reach Copy when Move is enabled. Verify the count and full destination. Repeat with the strip hidden using F5 and **Edit**.
- Search, cancel, sort and refresh. Check for lost marks or accidental opens. Try a prefix with several matches and one with none. Type in the list, insert a quoted name and accept a history suggestion. Check that the command waits for a separate Enter to run.
- Page a PDF, change the source cursor and close quick view. Verify the other list and marks. Resize the panes, change appearance, pin a folder pair and restart. Verify restoration on an ordinary launch and the behavior with explicit startup paths.
- Start two transfers, switch windows and verify independent completion. Resolve a conflict after deferring it. Compare the final name and **Reveal** with the files on disk. Disconnect a destination and retry after reconnection. Repeat with a full drive, failed source removal after a move and permanent deletion canceled from the keyboard.

For each issue record the build, task, input mode, observed result, expected result, and severity. A destructive mismatch, a false completion report, or a step inaccessible by keyboard or Narrator blocks release. Retest the affected path and record the outcome. Timing, assistive-technology behavior, and file integrity require the runnable build. Participant findings and release evidence are pending.
