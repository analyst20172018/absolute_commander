# Absolute Commander

**Product vision · Proposal for discovery · Owner: Product Manager**

Absolute Commander is a keyboard-first Windows file manager for people who work between two folders. It builds on the familiar Norton Commander and FAR Manager workflow. A user can mark a batch, inspect a different file and return to the batch without selecting it again. The Rust desktop application implements the handoff below. An engineering walkthrough can verify file outcomes. The proposed eight-participant study will measure switching cost and active time saved.

## 1. Problem definition

**Who hurts and when.** A project coordinator preparing a weekly handoff may have two folders called `Delivery`, twelve revised drawings, and one signed PDF that must survive the update. Copying is the easy part. The work is checking which delivery is open, which drawings belong in it, and what landed when a transfer stopped. Our first audience is Windows users who do this kind of batch filing several times a week.

**What we know.** In a 2010 study, 296 people retrieved 94% of their requested files by navigating their own folders. That result favors keeping familiar folder navigation. How often people misdirect a transfer, recheck a batch, or lose a version remains an open question for this product. [Bergman et al., *The effect of folder structure on personal file navigation*](https://research.ibm.com/publications/the-effect-of-folder-structure-on-personal-file-navigation)

**How much it costs.** The PM should watch a handoff in each participant’s usual setup and time the work of reopening folders, checking arrivals, and correcting mistakes. Multiply those minutes by the participant’s typical weekly batch count to estimate the recurring cost. Record lost versions separately, including whether the original could be recovered.

**Why now.** File Explorer already offers tabs and keyboard navigation. Total Commander already puts two folders side by side. A new Rust application for Windows earns its place only if it improves a task people already know how to do. We can test that claim with disposable files before funding a production file manager. [Microsoft’s File Explorer shortcuts](https://support.microsoft.com/en-us/accessibility/windows/keyboard-shortcuts-in-windows) · [Total Commander’s feature overview](https://www.ghisler.com/)

## 2. Vision one-pager

**Absolute Commander should let you put a batch of files in the right folder and know when you can hand it over.** You can browse and search local drives, attached storage, and Google Drive folders mounted by Drive for desktop. You can open files, create folders, and select, rename, copy, move, or delete items. Windows and the mounted drive enforce your existing permissions. Drive for desktop manages its own connection and synchronization.

### A handoff in Absolute Commander

A user can choose a drive for either pane from the keyboard, put a Google Drive folder on one side and a folder on C: on the other, then work in either direction. On a browse-only volume such as an ordinary FAT32 disk, the pane identifies that limit before the user selects a batch.

If the delivery folder is on Google Drive and already contains a file with the same name, the user can review both versions and choose **Replace existing file** to update the existing Drive file. When the destination cannot keep a downloaded file’s Windows origin mark, the user makes a separate choice about transferring it without the mark.

The workspace opens with two folder panes side by side. Use Up and Down to find a folder and Enter to open it. Continue through the folder tree this way until one pane shows the revised drawings and the other shows the project’s delivery folder. If you open the wrong project’s delivery folder, open `..` at the top of its list to return to the project folder. Press Tab in either file list to switch to the other. Each list keeps its own path, selection, and place as you work. Both stay visible in a narrow window, where filenames and extensions take priority over dates and sizes.

Both panes include hidden folders such as `AppData` in your Windows profile. From any folder you can jump straight to the root of its drive. If two deliveries share a project folder, you can open that folder in both panes with one shortcut, then browse to each delivery separately. You can also swap the two folders to put a delivery on your preferred side and keep your place in each list.

Press **Ctrl+Shift+F** to jump to a name in the current list. Use **Ctrl+F** to search the project tree. Esc returns you to the original list with your marks and cursor intact. If the drawing revisions differ only in their final characters, you can compare their suffixes and extensions in the list and read the cursor name below it.

Press **Ctrl+Q** to check a handoff note, image or PDF alongside the source files. Moving the cursor updates the preview while the receiving path stays visible. Esc brings back the other list. Use **F3** for a separate text viewer.

If you want the hash of a drawing before sending it, focus the drawing and start typing `Get-FileHash -LiteralPath`. The command line picks up your first character. Add a space, then press Ctrl+Enter to insert the drawing’s name. Press Enter to see the hash in a Windows PowerShell window opened in that pane’s folder. To repeat the check later, type the first few letters and choose the saved command.

Mark twelve drawings with Insert. The cursor can now rest on a spreadsheet while the drawings remain checked. Check the marked count and the **Destination** header for **D:\Atlas\Delivery**, then choose **Copy** on the key strip or press **F5**. With no marks, a file command applies to the current file or folder in Commander selection mode. The parent row `..` is always excluded. Once started, a copy keeps its destination even if you browse elsewhere. For a move, press **F6**. Paste goes to the folder where you invoke it.

For a longer transfer, progress appears while the drawings copy. Eleven arrive and the twelfth has the same name as the signed copy. The progress window shows both paths, sizes and dates. Choose **Keep both** to preserve the signed original, **Skip** to leave that drawing out or **Decide later** to keep working. Replacement always requires a choice. Even a quick transfer leaves a result that you can inspect or dismiss. **Reveal** takes you to the actual new filename and **Details** lists the batch outcomes. If the drive disconnects, you can see which files still need attention, reconnect the drive and retry those files.

For next week’s delivery, pin both folders together with **Ctrl+D**. The workspace can restore each folder and cursor on launch. **Options** lets you disable restoration, switch to Windows selection, choose a light or dark workspace, and tune the type, spacing and columns. The divider and function strip adapt to the available space.

### What must hold across the interface

- **Keyboard and screen reader access.** The path, selection count, and keyboard focus remain distinguishable in a Windows contrast theme. A screen reader announces the folder, selection, destination, and transfer outcome. Every step in the handoff works from the keyboard. [Microsoft’s Windows accessibility checklist](https://learn.microsoft.com/en-us/windows/apps/design/accessibility/accessibility-checklist)
- **Replacement and deletion.** An ordinary copy starts directly. An overwrite requires an explicit choice. Delete uses the Recycle Bin where available. For a large folder you want to remove permanently, Shift+Delete lets you bypass the Recycle Bin. Every permanent deletion names the affected items and asks before proceeding. Deleting a folder that contains links removes those links and preserves their targets. During a long deletion you can follow progress, continue browsing, and stop further work.

### What would justify building it?

Recruit eight people who handle batches several times a week, including keyboard-first and pointer-first users. Give each person equivalent handoffs in their usual Windows file manager and in a disposable prototype. Alternate which tool they try first. Include two similarly named destinations and a signed file to preserve. Interrupt each transfer, ask which files still need attention, then let the participant finish and inspect the resulting files.

**Proposed decision.** Advance to a Rust implementation trial if at least seven of eight finish unaided and correctly identify outstanding work, nobody unintentionally replaces or loses a file, and the median participant spends at least 20% less active time on correctly completed paired tasks. Exclude unattended copy time. Any unintended loss calls for a redesign and retest. If the usual tools perform as well, stop before committing a development team. These thresholds guide the prototype decision. Actual user baselines still need to be measured.
