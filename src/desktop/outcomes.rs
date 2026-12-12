//! Same-session transfer receipts. Only an explicit Reveal changes a pane.
use super::*;
use std::fmt::Write;

const HISTORY: usize = 8;
const HISTORY_ROWS: usize = 16_384;
const PAGE: usize = 100;

struct Row {
    state: State,
    source: PathBuf,
    destination: PathBuf,
    detail: String,
}

impl Row {
    fn arrived(&self) -> bool {
        matches!(
            self.state,
            State::Copied | State::Moved | State::OriginalRemains
        )
    }

    fn renamed(&self) -> bool {
        self.source.file_name() != self.destination.file_name()
    }
}

/// Keep the final paths, not decision snapshots, handles, or clipboard objects.
#[derive(Default)]
pub(super) struct Entries(BTreeMap<u64, Row>);

impl Entries {
    pub(super) fn record(&mut self, item: ItemRecord) {
        self.0.insert(
            item.id,
            Row {
                state: item.state,
                source: item.source,
                destination: item.destination,
                detail: item.detail,
            },
        );
    }
}

struct Receipt {
    destination: PathBuf,
    pane: usize,
    arrived: usize,
    label: String,
    reveal: Option<PathBuf>,
    rows: Vec<Row>,
}

impl Receipt {
    fn new(summary: &Summary, entries: Entries, pane: usize, stopped: bool) -> Self {
        let rows: Vec<_> = entries.0.into_values().collect();
        let arrival = rows.iter().filter(|row| row.arrived()).min_by_key(|row| {
            // A renamed arrival is particularly hard to find. Otherwise prefer
            // a submitted root over a nested file in a recursive operation.
            (
                !row.renamed(),
                row.destination.parent() != Some(&summary.destination),
            )
        });
        let mut label = if stopped {
            "Stopped · ".to_owned()
        } else {
            String::new()
        };
        label.push_str(&summary_label(summary));
        if let Some(row) = arrival
            && let Some(name) = row.destination.file_name()
        {
            if row.renamed() {
                let _ = write!(label, " · Kept as {}", name.to_string_lossy());
            } else if rows.len() == 1 {
                let _ = write!(label, " · {}", name.to_string_lossy());
            }
        }
        let _ = write!(label, " · {}", summary.destination.display());
        Self {
            destination: summary.destination.clone(),
            pane,
            arrived: rows.iter().filter(|row| row.arrived()).count(),
            reveal: arrival.map(|row| row.destination.clone()),
            label,
            rows,
        }
    }

    fn pages(&self) -> usize {
        self.rows.len().div_ceil(PAGE).max(1)
    }

    fn details(&self, page: usize) -> String {
        let mut result = self.label.clone();
        for row in self.rows.iter().skip(page * PAGE).take(PAGE) {
            let _ = write!(result, "\n\n{}", state_label(row.state));
            if !row.detail.is_empty() && row.detail != state_label(row.state) {
                let _ = write!(result, " — {}", row.detail);
            }
            let _ = write!(
                result,
                "\nFrom  {}\nTo       {}",
                row.source.display(),
                row.destination.display()
            );
        }
        result
    }
}

#[derive(Default)]
pub(super) struct Outcomes(VecDeque<Receipt>);

impl Outcomes {
    pub(super) fn finish(
        &mut self,
        summary: &Summary,
        entries: Entries,
        pane: usize,
        stopped: bool,
    ) {
        self.0
            .push_front(Receipt::new(summary, entries, pane, stopped));
        // Keep the newest job whole, even if it fills the history on its own.
        while self.0.len() > HISTORY
            || (self.0.len() > 1
                && self.0.iter().map(|r| r.rows.len()).sum::<usize>() > HISTORY_ROWS)
        {
            self.0.pop_back();
        }
    }

    fn details(&self, owner: HWND) {
        let count = self.0.iter().map(Receipt::pages).sum::<usize>();
        shell::dialogs::outcome_pages(owner as isize, count, |mut page| {
            for receipt in &self.0 {
                if page < receipt.pages() {
                    return receipt.details(page);
                }
                page -= receipt.pages();
            }
            String::new()
        });
    }
}

impl App {
    // Keep an arrival count beside its folder, including after a pane swap.
    // An unrelated folder should never inherit a previous destination's count.
    pub(super) fn pane_arrivals(&self, index: usize) -> usize {
        let Some(receipt) = self.outcomes.0.front() else {
            return 0;
        };
        let pane = &self.panes[index];
        if pane.query.is_none()
            && !pane.listing
            && pane.root == receipt.destination
            && (index == receipt.pane || self.panes[receipt.pane].root != receipt.destination)
        {
            receipt.arrived
        } else {
            0
        }
    }

    pub(super) fn outcome_label(&self) -> Option<String> {
        self.outcomes.0.front().map(|receipt| receipt.label.clone())
    }

    pub(super) fn outcome_can_reveal(&self) -> bool {
        self.outcomes
            .0
            .front()
            .is_some_and(|receipt| receipt.reveal.is_some())
    }

    pub(super) fn outcome_action(&mut self, id: u16) {
        if id == RESULT_DISMISS
            && !self.last_status.is_empty()
            && self.outcome_label().as_deref() != Some(&self.last_status)
        {
            self.say("");
            self.panes[self.active].focus_list();
            return;
        }
        let Some(receipt) = self.outcomes.0.front() else {
            return;
        };
        match id {
            RESULT_DETAILS => self.outcomes.details(self.hwnd),
            RESULT_REVEAL => {
                let Some(path) = receipt.reveal.clone() else {
                    return;
                };
                let Some(parent) = path.parent().map(Path::to_path_buf) else {
                    return;
                };
                let valid = catalog::validate_local(&parent)
                    .and_then(|_| std::fs::symlink_metadata(&path).map_err(|e| e.to_string()));
                if let Err(error) = valid {
                    self.error(
                        "Could not reveal this arrival",
                        format!("{}\n{error}", path.display()),
                    );
                    return;
                }
                // Follow swaps. If the user navigated in both panes, use the
                // original receiver and keep its current folder in Back.
                let receiver = [receipt.pane, 1 - receipt.pane]
                    .into_iter()
                    .find(|&p| {
                        self.panes[p].root == parent || self.panes[p].root == receipt.destination
                    })
                    .unwrap_or(receipt.pane);
                self.activate(receiver);
                if self.commander
                    && self.panes[receiver].root == parent
                    && self.panes[receiver].query.is_none()
                {
                    // The file may have arrived before the scheduled refresh.
                    // Preserve unrelated marks, even when that scan is underway.
                    self.remember_position(receiver);
                    self.reveal_after_scan(receiver, path);
                    self.scan(receiver, false);
                } else {
                    self.open_folder(receiver, parent, true, Some(path));
                }
                self.panes[receiver].focus_list();
            }
            RESULT_DISMISS => {
                self.outcomes.0.pop_front();
                self.update_labels();
                if self.transfer_status_until.is_some() {
                    self.say("");
                }
                self.panes[self.active].focus_list();
                self.layout();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[test]
fn kept_name_survives_refresh_and_reveal_preserves_both_mark_sets() {
    use super::keyboard_tests::{close_test_workspace, finish_scans, temp_root, test_workspace};
    use std::{fs, thread};

    let root = temp_root("arrival");
    let source = root.join("source");
    let destination = root.join("delivery");
    fs::create_dir_all(&source).unwrap();
    fs::create_dir_all(&destination).unwrap();
    let incoming = source.join("notes.txt");
    let existing = destination.join("notes.txt");
    let other = source.join("other.txt");
    fs::write(&incoming, "new").unwrap();
    fs::write(&existing, "signed").unwrap();
    fs::write(&other, "other").unwrap();

    let mut app = test_workspace();
    app.commander = true;
    ui::place(app.hwnd, 0, 0, 1100, 700);
    app.open_folder(0, source, false, None);
    app.open_folder(1, destination.clone(), false, None);
    finish_scans(&mut app);
    for pane in &app.panes {
        ui::select(pane.list, 1);
    }
    app.panes[0].focus_list();
    app.start_transfer(
        Action::Copy,
        vec![incoming.clone(), other],
        destination.clone(),
        None,
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let wait = |app: &mut App, done: fn(&App) -> bool| {
        while !done(app) {
            assert!(Instant::now() < deadline, "timed out waiting for transfer");
            app.handle(Input::Tick);
            thread::sleep(Duration::from_millis(5));
        }
    };
    wait(&mut app, |app| {
        app.transfers.values().any(|t| t.window.comparing())
    });
    let window = app.transfers.values().next().unwrap().window.hwnd;
    // The independent copy can trigger a refresh before the conflict is
    // displayed. The source summary holds focus while its list is disabled.
    let pane = &app.panes[0];
    assert_eq!(
        unsafe { GetFocus() },
        list_focus_target(pane.list, pane.summary, pane.listing)
    );
    finish_scans(&mut app);
    assert_eq!(unsafe { GetFocus() }, app.panes[0].list);
    app.progress_command(window, progress::Command::Resolve(Choice::KeepBoth));
    wait(&mut app, |app| {
        app.transfers.is_empty() && app.refresh_at.is_none()
    });
    finish_scans(&mut app);
    assert_eq!(unsafe { GetFocus() }, app.panes[0].list);
    assert_eq!(app.paths(0).unwrap(), std::slice::from_ref(&incoming));
    assert_eq!(app.paths(1).unwrap(), std::slice::from_ref(&existing));
    assert!(app.outcome_label().unwrap().contains("notes (2).txt"));
    assert_eq!(app.pane_arrivals(1), 2);
    assert_eq!(app.pane_arrivals(0), 0);
    let receipt = &app.outcomes.0[0];
    assert!(receipt.details(0).contains("other.txt"));
    assert!(receipt.details(0).contains("notes (2).txt"));
    app.outcome_action(RESULT_REVEAL);
    finish_scans(&mut app);
    assert_eq!(app.active, 1);
    assert_eq!(app.paths(0).unwrap(), [incoming]);
    assert_eq!(app.paths(1).unwrap(), std::slice::from_ref(&existing));
    let row = ui::focused_row(app.panes[1].list).unwrap();
    let revealed = display(|d| {
        let listing = &d.listings[1];
        listing
            .catalog
            .entry_for_action(listing.catalog_index(row).unwrap())
            .unwrap()
            .unwrap()
            .path
    });
    assert_eq!(revealed, destination.join("notes (2).txt"));
    assert_eq!(fs::read_to_string(revealed).unwrap(), "new");
    assert_eq!(fs::read_to_string(existing).unwrap(), "signed");
    app.outcome_action(RESULT_DISMISS);
    assert!(app.outcome_label().is_none());
    assert_eq!(app.pane_arrivals(1), 0);
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(test)]
#[test]
fn skipped_entries_never_offer_reveal_and_details_are_paged() {
    let summary = Summary {
        job: 1,
        action: Action::Move,
        destination: r"D:\Delivery".into(),
        total: PAGE + 1,
        queued: 0,
        working: 0,
        completed: 0,
        conflicts: 0,
        skipped: PAGE + 1,
        unfinished: 0,
        original_remains: 0,
        inspection: 0,
        file_progress: None,
    };
    let mut rows = Entries::default();
    for id in 1..=summary.total as u64 {
        let name = format!("report-{id}.pdf");
        rows.record(ItemRecord {
            job: 1,
            id,
            revision: 1,
            source: Path::new(r"C:\Source").join(&name),
            destination: summary.destination.join(&name),
            state: State::Skipped,
            detail: "Skipped by user".into(),
            decision: None,
        });
    }
    let receipt = Receipt::new(&summary, rows, 0, false);
    assert!(receipt.reveal.is_none());
    assert_eq!(receipt.pages(), 2);
    let last = format!("report-{}.pdf", PAGE + 1);
    assert!(!receipt.details(0).contains(&last));
    assert!(receipt.details(1).contains(&last));
    assert!(receipt.details(1).contains("Skipped by user"));
}
