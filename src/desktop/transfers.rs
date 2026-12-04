use super::*;
use crate::transfer::Decision;
use std::collections::BTreeSet;

const STATUS_DURATION: Duration = Duration::from_secs(2);

pub(super) struct Transfer {
    pub(super) window: progress::ProgressWindow,
    started: Instant,
    summary: Option<Summary>,
    issues: BTreeMap<u64, ItemRecord>,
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
                clipboard,
                stopping: false,
                awaiting_update: true,
            },
        );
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
                let backwards = key_down(VK_SHIFT);
                let step = if backwards { windows.len() - 1 } else { 1 };
                let next = windows[(index + step) % windows.len()];
                if let Some(job) = self.deletion.as_ref().filter(|job| job.window.hwnd == next) {
                    job.activate();
                } else {
                    unsafe { SetActiveWindow(next) };
                }
            }
            return true;
        }
        if is_progress {
            return unsafe { IsDialogMessageW(root, message) } != 0;
        }
        root == self.hwnd
            && matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN)
            && self.key(message)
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
                    } else if t.issues.remove(&i.id).is_some() {
                        changed.insert(i.job);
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
                let result = if t.stopping {
                    "Transfer stopped".to_owned()
                } else {
                    summary_label(s)
                };
                announcements.push(format!("{} · {result}", s.destination.display()));
                if let Err(e) = self.dismiss_transfer(job) {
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
        if let Some(t) = self.transfers.remove(&job) {
            self.engine.forget(job);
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
            Command::Retry | Command::Review if self.deletion.is_some() => {
                ui::msg(
                    hwnd,
                    "Transfer",
                    "Finish the current deletion first.",
                    MB_ICONINFORMATION,
                );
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
                    let desc = format!(
                        "Incoming\n{}\n{}  ·  {}\n\nExisting\n{}\n{}  ·  {}",
                        conflict.incoming.path.display(),
                        ui::byte_size(conflict.incoming.size),
                        ui::date(conflict.incoming.modified),
                        conflict.existing.path.display(),
                        ui::byte_size(conflict.existing.size),
                        ui::date(conflict.existing.modified)
                    );
                    let choice = match shell::compare(
                        hwnd as isize,
                        &desc,
                        conflict.choices.contains(&Choice::Replace),
                    ) {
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
