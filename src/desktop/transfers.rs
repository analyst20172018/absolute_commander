use super::*;
use crate::transfer::Decision;
use std::collections::BTreeSet;

const STATUS_DURATION: Duration = Duration::from_secs(2);

pub(super) struct Transfer {
    pub(super) window: progress::ProgressWindow,
    started: Instant,
    summary: Option<Summary>,
    issues: BTreeMap<u64, ItemRecord>,
    settled: outcomes::Entries,
    receiver: usize,
    deferred: Option<(u64, u64)>,
    clipboard: Option<shell::ClipboardFiles>,
    stopping: bool,
    awaiting_update: bool,
}

impl Transfer {
    pub(super) fn busy(&self) -> bool {
        self.awaiting_update
            || self
                .summary
                .as_ref()
                .is_none_or(|s| s.working + s.queued > 0)
    }

    pub(super) fn can_stop(&self) -> bool {
        self.busy() || self.summary.as_ref().is_some_and(|s| s.conflicts > 0)
    }

    fn review_item(&self) -> Option<&ItemRecord> {
        let s = self.summary.as_ref()?;
        self.issues
            .values()
            .find(|i| s.conflicts > 0 && i.state == State::NeedsDecision)
            .or_else(|| {
                self.issues
                    .values()
                    .find(|i| s.original_remains > 0 && i.state == State::OriginalRemains)
            })
    }

    fn update_window(&self) {
        if let Some(s) = &self.summary {
            let item = self.review_item().or_else(|| {
                self.issues.values().find(|i| {
                    (s.unfinished > 0 && i.state == State::Unfinished)
                        || (s.inspection > 0 && i.state == State::NeedsInspection)
                })
            });
            if !self.busy()
                && !self.stopping
                && s.issue_count() == 1
                && let Some(i) = item
                && self.deferred != Some((i.id, i.revision))
                && let Some(Decision::NameConflict(conflict)) = &i.decision
            {
                self.window.compare(s, conflict);
                return;
            }
            self.window
                .update(s, self.stopping, item, self.issues.len() == s.issue_count());
        }
    }
}

impl App {
    pub(super) fn start_transfer(
        &mut self,
        action: Action,
        sources: Vec<PathBuf>,
        target: PathBuf,
        clipboard: Option<shell::ClipboardFiles>,
    ) {
        let window = match progress::ProgressWindow::new(self.hwnd, action) {
            Ok(window) => window,
            Err(error) => {
                self.error("Could not start transfer", error);
                return;
            }
        };
        let verb = if action == Action::Copy {
            "Copying"
        } else {
            "Moving"
        };
        self.say(format!("{verb} to {}…", target.display()));
        self.transfer_status_until = Some(Instant::now() + STATUS_DURATION);
        let job = self.engine.start(action, sources, target);
        self.transfers.insert(
            job,
            Transfer {
                window,
                started: Instant::now(),
                summary: None,
                issues: BTreeMap::new(),
                settled: outcomes::Entries::default(),
                receiver: if clipboard.is_some() {
                    self.active
                } else {
                    1 - self.active
                },
                deferred: None,
                clipboard,
                stopping: false,
                awaiting_update: true,
            },
        );
    }

    pub(super) fn cycle_progress(&self, root: HWND, backwards: bool) {
        let delete_window = self.deletion.as_ref().map(|job| job.window.hwnd);
        let mut windows = vec![self.hwnd];
        windows.extend(
            self.transfers
                .values()
                .map(|t| t.window.hwnd)
                .chain(delete_window)
                .filter(|&hwnd| unsafe { IsWindowVisible(hwnd) } != 0),
        );
        if windows.len() > 1 {
            let index = windows.iter().position(|&w| w == root).unwrap_or(0);
            let step = if backwards { windows.len() - 1 } else { 1 };
            let next = windows[(index + step) % windows.len()];
            if let Some(job) = self.deletion.as_ref().filter(|job| job.window.hwnd == next) {
                job.activate();
            } else if let Some(t) = self.transfers.values().find(|t| t.window.hwnd == next) {
                t.window.activate();
            } else {
                unsafe { SetActiveWindow(next) };
            }
        }
    }

    pub(super) fn route_message(&mut self, message: &MSG) -> bool {
        let root = unsafe { GetAncestor(message.hwnd, GA_ROOT) };
        let delete_window = self.deletion.as_ref().map(|job| job.window.hwnd);
        let is_progress =
            delete_window == Some(root) || self.transfers.values().any(|t| t.window.hwnd == root);
        if message.message == WM_KEYDOWN
            && message.wParam == usize::from(VK_F6)
            && (root == self.hwnd || is_progress)
            && key_down(VK_CONTROL)
            && !key_down(VK_MENU)
            && !key_down(VK_LWIN)
            && !key_down(VK_RWIN)
        {
            if key_repeated(message) {
                return true;
            }
            self.cycle_progress(root, key_down(VK_SHIFT));
            return true;
        }
        if is_progress {
            if message.message == WM_KEYDOWN {
                let key = message.wParam as u16;
                if matches!(key, VK_RETURN | VK_ESCAPE) && key_repeated(message) {
                    return true;
                }
                if key == VK_ESCAPE
                    && self
                        .transfers
                        .values()
                        .any(|t| t.window.hwnd == root && t.window.comparing())
                {
                    self.progress_command(root, progress::Command::Later);
                    return true;
                }
            }
            return unsafe { IsDialogMessageW(root, message) } != 0;
        }
        if root != self.hwnd {
            return false;
        }
        match message.message {
            WM_KEYDOWN | WM_SYSKEYDOWN => self.key(message),
            WM_CHAR => self.type_in_command_line(message),
            WM_SYSCHAR => self.fast_find_char(message),
            _ => false,
        }
    }

    pub(super) fn poll_transfers(&mut self) {
        let now = Instant::now();
        if self.transfer_status_until.is_some_and(|at| now >= at) {
            self.say("");
        }
        let mut changed = BTreeSet::new();
        let mut announcements = Vec::new();
        let mut recovery_changed = false;
        for event in self.engine.drain() {
            match event {
                Event::Item(i) => {
                    let Some(t) = self.transfers.get_mut(&i.job) else {
                        continue;
                    };
                    if matches!(
                        i.state,
                        State::NeedsDecision
                            | State::Unfinished
                            | State::OriginalRemains
                            | State::NeedsInspection
                    ) {
                        changed.insert(i.job);
                        t.issues.insert(i.id, i);
                    } else {
                        if t.issues.remove(&i.id).is_some() {
                            changed.insert(i.job);
                        }
                        if matches!(i.state, State::Copied | State::Moved | State::Skipped) {
                            t.settled.record(i);
                        }
                    }
                }
                Event::Summary(s) => {
                    let Some(t) = self.transfers.get_mut(&s.job) else {
                        continue;
                    };
                    if !t.stopping
                        && s.issue_count() > 0
                        && (t
                            .summary
                            .as_ref()
                            .is_none_or(|prev| prev.issue_count() == 0)
                            || (s.working + s.queued == 0 && t.busy()))
                    {
                        announcements.push(format!(
                            "{} · {}",
                            s.destination.display(),
                            summary_label(&s)
                        ));
                    }
                    if s.working + s.queued == 0 && t.busy() {
                        self.refresh_at = Some(now + Duration::from_millis(180));
                    }
                    changed.insert(s.job);
                    t.awaiting_update = false;
                    t.summary = Some(s);
                }
                Event::Recovery(r) => {
                    announcements.push(r.detail.clone());
                    if r.pending {
                        self.recovery.insert(r.id.clone(), r);
                    } else {
                        self.recovery.remove(&r.id);
                    }
                    recovery_changed = true;
                }
            }
        }
        if recovery_changed {
            self.layout();
        }
        // A slow operation can still be in admission without another worker update.
        changed.extend(
            self.transfers
                .iter()
                .filter(|(_, t)| {
                    (unsafe { IsWindowVisible(t.window.hwnd) == 0 })
                        && now.duration_since(t.started) >= PROGRESS_DELAY
                })
                .map(|(&job, _)| job),
        );
        for job in changed {
            let t = self.transfers.get_mut(&job).unwrap();
            let Some(s) = t.summary.as_ref() else {
                continue;
            };
            let attention = s.issue_count();
            if !t.can_stop()
                && (attention == 0 || (t.stopping && s.original_remains + s.inspection == 0))
            {
                let result = self.dismiss_transfer(job);
                if let Some(label) = self.outcome_label() {
                    announcements.push(label);
                }
                if let Err(e) = result {
                    announcements.push(format!("Clipboard completion: {e}"));
                }
            } else if attention > 0 || now.duration_since(t.started) >= PROGRESS_DELAY {
                if !t.can_stop() {
                    t.stopping = false;
                }
                t.update_window();
            }
        }
        if !announcements.is_empty() {
            self.say(announcements.join("   •   "));
            unsafe {
                NotifyWinEvent(EVENT_OBJECT_LIVEREGIONCHANGED, self.status, OBJID_CLIENT, 0);
            }
            self.transfer_status_until = Some(now + STATUS_DURATION);
        }
    }

    fn dismiss_transfer(&mut self, job: u64) -> std::io::Result<()> {
        if let Some(mut t) = self.transfers.remove(&job) {
            self.engine.forget(job);
            if let Some(summary) = &t.summary {
                for issue in t.issues.into_values() {
                    t.settled.record(issue);
                }
                self.outcomes
                    .finish(summary, t.settled, t.receiver, t.stopping);
                self.update_labels();
                self.layout();
            }
            if let Some(c) = t.clipboard {
                return c.finish(
                    t.summary
                        .is_some_and(|s| s.total > 0 && s.total == s.completed),
                );
            }
        }
        Ok(())
    }

    pub(super) fn progress_command(&mut self, hwnd: HWND, cmd: progress::Command) {
        use progress::Command;
        if let Some(job) = &self.deletion
            && job.window.hwnd == hwnd
        {
            if cmd == Command::Close {
                job.request_stop();
            }
            return;
        }
        let Some((&job, t)) = self
            .transfers
            .iter_mut()
            .find(|(_, t)| t.window.hwnd == hwnd)
        else {
            return;
        };
        match cmd {
            Command::Close if t.can_stop() => {
                if !t.stopping {
                    t.stopping = true;
                    self.engine.stop(job);
                    t.update_window();
                }
            }
            Command::Close => {
                if let Err(e) = self.dismiss_transfer(job) {
                    self.error("Clipboard completion", e);
                }
            }
            Command::Details => {
                let details = t
                    .issues
                    .values()
                    .map(|i| {
                        format!(
                            "{} — {}\nSource: {}\nDestination: {}",
                            state_label(i.state),
                            i.detail,
                            i.source.display(),
                            i.destination.display()
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if !details.is_empty() {
                    shell::transfer_details(hwnd as isize, &details);
                }
            }
            Command::Later if t.window.comparing() && !t.awaiting_update => {
                t.deferred = t.review_item().map(|item| (item.id, item.revision));
                t.update_window();
            }
            Command::Retry | Command::Review | Command::Resolve(_) if self.deletion.is_some() => {
                ui::msg(
                    hwnd,
                    "Transfer",
                    "Finish the current deletion first.",
                    MB_ICONINFORMATION,
                );
            }
            Command::Resolve(choice)
                if t.window.comparing() && !t.stopping && !t.awaiting_update =>
            {
                let Some(i) = t.review_item() else { return };
                if let Some(Decision::NameConflict(conflict)) = &i.decision
                    && conflict.choices.contains(&choice)
                {
                    self.engine.resolve_at(job, i.id, i.revision, choice);
                    t.awaiting_update = true;
                    t.window.resolving();
                }
            }
            Command::Retry
                if !t.stopping
                    && !t.busy()
                    && t.summary.as_ref().is_some_and(|s| s.unfinished > 0) =>
            {
                t.awaiting_update = true;
                self.engine.retry(job);
            }
            Command::Review if !t.stopping && !t.awaiting_update => {
                let Some(i) = t.review_item() else { return };
                if let Some(Decision::NameConflict(conflict)) = &i.decision {
                    let choice = match shell::compare(hwnd as isize, conflict) {
                        shell::ConflictChoice::KeepBoth => Choice::KeepBoth,
                        shell::ConflictChoice::Skip => Choice::Skip,
                        shell::ConflictChoice::Replace => Choice::Replace,
                        shell::ConflictChoice::Later => return,
                    };
                    self.engine.resolve_at(job, i.id, i.revision, choice);
                    t.awaiting_update = true;
                } else if matches!(i.decision, Some(Decision::DownloadMark(_))) {
                    let Some(summary) = &t.summary else { return };
                    if let Some(choice) = shell::review_download_mark(
                        hwnd as isize,
                        summary.action,
                        &i.source,
                        &i.destination,
                    ) {
                        self.engine.resolve_at(job, i.id, i.revision, choice);
                        t.awaiting_update = true;
                    }
                } else if i.state == State::OriginalRemains
                    && ui::msg(
                        hwnd,
                        "Finish move",
                        &format!(
                            "{}\n\nSource: {}\nDestination: {}\n\nRecheck both files and remove the original if each still matches its verified contents?",
                            i.detail,
                            i.source.display(),
                            i.destination.display()
                        ),
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                    ) == IDYES
                {
                    self.engine.finish_move(job, i.id, i.revision);
                    t.awaiting_update = true;
                }
            }
            _ => {}
        }
    }

    pub(super) fn recover(&mut self) {
        for r in self.recovery.values() {
            let message = format!(
                "{}\n\nOriginal: {}\nPreserved file: {}\n\nInspect and restore the preserved original?",
                r.detail,
                r.original.display(),
                r.saved.display()
            );
            if ui::msg(
                self.hwnd,
                "Interrupted replacement",
                &message,
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            ) == IDYES
            {
                self.engine.restore(&r.id);
                break;
            }
        }
    }
}
