use super::*;
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Recycle,
    Permanent,
}

pub(super) struct Deletion {
    pub(super) window: progress::ProgressWindow,
    started: Instant,
    stop: Arc<AtomicBool>,
    pending: Arc<Mutex<Option<shell::DeleteProgress>>>,
    current: shell::DeleteProgress,
    worker: JoinHandle<Result<shell::DeleteOutcome, String>>,
}

impl Deletion {
    pub(super) fn start(owner: HWND, paths: Vec<PathBuf>, mode: Mode) -> Result<Self, String> {
        let current = shell::DeleteProgress {
            phase: shell::DeletePhase::Scanning,
            current: paths.first().ok_or("Select an item to delete.")?.clone(),
            processed: 0,
            total: None,
            deleted: 0,
            failed: 0,
        };
        let window = progress::ProgressWindow::new_delete(owner)?;
        let dialog = window.hwnd as isize;
        let stop = Arc::new(AtomicBool::new(false));
        let pending = Arc::new(Mutex::new(None));
        let worker_stop = Arc::clone(&stop);
        let worker_progress = Arc::clone(&pending);
        let worker = thread::Builder::new()
            .name("delete".into())
            .spawn(move || {
                let _apartment = shell::initialize().map_err(|e| e.to_string())?;
                let progress = |update| {
                    *worker_progress.lock().unwrap() = Some(update);
                };
                let outcome = match mode {
                    Mode::Recycle => shell::delete(dialog, &paths, &worker_stop, progress),
                    Mode::Permanent => shell::delete_permanently(
                        &paths,
                        &worker_stop,
                        |roots| shell::dialogs::confirm_delete(
                            dialog,
                            roots,
                            "This skips the Recycle Bin and cannot be undone. Deleting a folder also deletes its contents.",
                        ),
                        progress,
                    ),
                };
                Ok(outcome)
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            window,
            started: Instant::now(),
            stop,
            pending,
            current,
            worker,
        })
    }

    fn show(&self) {
        self.window
            .update_delete(&self.current, self.stop.load(Ordering::Relaxed));
    }

    pub(super) fn activate(&self) {
        self.show();
        unsafe {
            if IsWindowEnabled(self.window.hwnd) != 0 {
                SetActiveWindow(self.window.hwnd);
            } else {
                // The worker owns the modal confirmation that disabled this window.
                SetForegroundWindow(GetWindow(self.window.hwnd, GW_ENABLEDPOPUP));
            }
        }
    }

    pub(super) fn request_stop(&self) {
        if !self.stop.swap(true, Ordering::Relaxed) {
            self.show();
        }
    }

    fn update(&mut self) {
        let update = self.pending.lock().unwrap().take();
        let changed = update.is_some();
        if let Some(update) = update {
            self.current = update;
        }
        let visible = unsafe { IsWindowVisible(self.window.hwnd) } != 0;
        if (visible && changed)
            || (!visible
                && (self.started.elapsed() >= PROGRESS_DELAY
                    || self.current.phase == shell::DeletePhase::ConfirmingPermanent))
        {
            self.show();
        }
    }

    fn finish(self) -> Result<shell::DeleteOutcome, String> {
        self.worker.join().map_err(|_| {
            "The deletion worker exited unexpectedly. Check the selected items.".to_owned()
        })?
    }
}

impl App {
    pub(super) fn poll_deletion(&mut self) {
        let Some(job) = &mut self.deletion else {
            return;
        };
        if !job.worker.is_finished() {
            job.update();
            return;
        }
        let result = self.deletion.take().unwrap().finish();
        self.refresh_all();
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                self.error("Deletion interrupted", error);
                return;
            }
        };
        let mut summary = format!("{} deleted", outcome.deleted);
        if outcome.stopped {
            summary = format!("Deletion stopped · {summary}");
            if let Some(count) = outcome.unprocessed {
                let _ = write!(summary, " · {count} remaining");
            }
        }
        if !outcome.issues.is_empty() {
            let count = outcome.issues.len();
            let description = if count == 1 {
                "item needs"
            } else {
                "items need"
            };
            let _ = write!(summary, " · {count} {description} attention");
        }
        self.say(&summary);
        unsafe { NotifyWinEvent(EVENT_OBJECT_LIVEREGIONCHANGED, self.status, OBJID_CLIENT, 0) };
        if !outcome.issues.is_empty() {
            let mut details = summary;
            for (path, error) in outcome.issues {
                let _ = write!(details, "\n\n{} — {error}", path.display());
            }
            shell::dialogs::operation_details(self.hwnd as isize, "Deletion results", &details);
        }
    }
}
