//! Incremental debounced filesystem watcher driving `scan::reconcile` on macOS.
use crate::{
    scan::{self, identity::Anchor, Shared, Stats, Tree},
    ui::tr,
};
use eframe::egui::Context;
use notify::{RecursiveMode, Watcher};
use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

pub const MAX_PARENTS: usize = 512;
const QUIET: Duration = Duration::from_millis(230);
const BURST_LIMIT: Duration = Duration::from_millis(780);
const ROOT_CHECK_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Changes {
    pub parents: BTreeSet<PathBuf>,
    pub full: bool,
    pub unavailable: bool,
}

impl Changes {
    pub fn empty(&self) -> bool {
        !self.full && !self.unavailable && self.parents.is_empty()
    }

    pub fn full() -> Self {
        Self {
            full: true,
            ..Self::default()
        }
    }

    pub fn unavailable() -> Self {
        Self {
            unavailable: true,
            ..Self::default()
        }
    }

    pub fn add(&mut self, other: Self) {
        self.full |= other.full;
        self.unavailable |= other.unavailable;
        if !self.full && !self.unavailable {
            self.parents.extend(other.parents);
            if self.parents.len() > MAX_PARENTS {
                self.full = true;
            }
        }
        if self.full || self.unavailable {
            self.parents.clear();
        }
    }

    /// Records the parent directory of `event_path` relative to `root`.
    /// Paths outside `root` or containing traversal segments are ignored.
    pub fn record_path(&mut self, root: &Path, event_path: &Path) {
        if self.full || self.unavailable {
            return;
        }
        let Ok(rel) = event_path.strip_prefix(root) else {
            return;
        };
        if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            self.full = true;
            self.parents.clear();
            return;
        }
        let parent = rel.parent().unwrap_or_else(|| Path::new("")).to_path_buf();
        self.parents.insert(parent);
        if self.parents.len() > MAX_PARENTS {
            self.full = true;
            self.parents.clear();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Watching,
    Updating,
    Resync,
    Unavailable,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Watching => tr("Watching changes", "Acompanhando alterações"),
            Self::Updating => tr("Updating affected folders", "Atualizando pastas afetadas"),
            Self::Resync => tr(
                "Changes may be missing; reading again",
                "Pode haver alterações pendentes; relendo a origem",
            ),
            Self::Unavailable => tr(
                "Location unavailable or changed; select it again",
                "Origem indisponível ou alterada; selecione-a novamente",
            ),
        }
    }
}

type Updated = (Tree, Arc<Stats>);

struct Refresh {
    cancel: Option<Arc<Stats>>,
    receive: mpsc::Receiver<Option<Updated>>,
}

impl Drop for Refresh {
    fn drop(&mut self) {
        if let Some(stats) = &self.cancel {
            stats.cancel.store(true, Relaxed);
        }
    }
}

fn is_root(path: &Path, anchor: &Anchor) -> bool {
    Anchor::capture(path).as_ref() == Some(anchor)
}

pub struct Session {
    pub anchor: Anchor,
    pub status: Status,
    mailbox: Arc<Mutex<Changes>>,
    stop: Arc<AtomicBool>,
    gathering: Arc<AtomicBool>,
    pending: Changes,
    running: Option<Refresh>,
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl Session {
    pub fn start(path: PathBuf, anchor: Anchor, ctx: &Context) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let mailbox = Arc::new(Mutex::new(Changes::full()));
        let gathering = Arc::new(AtomicBool::new(false));
        let (event_tx, event_rx) = mpsc::channel::<Changes>();

        let root_for_cb = path.clone();
        let stop_for_cb = stop.clone();
        let watcher_res = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if stop_for_cb.load(Relaxed) {
                return;
            }
            match res {
                Ok(event) => {
                    if event.kind.is_access() {
                        return;
                    }
                    let mut batch = Changes::default();
                    if event.need_rescan() {
                        batch = Changes::full();
                    } else {
                        for p in &event.paths {
                            batch.record_path(&root_for_cb, p);
                        }
                    }
                    if !batch.empty() {
                        let _ = event_tx.send(batch);
                    }
                }
                Err(_) => {
                    let _ = event_tx.send(Changes::full());
                }
            }
        })
        .and_then(|mut w| {
            w.watch(&path, RecursiveMode::Recursive)?;
            Ok(w)
        });

        let watcher = match watcher_res {
            Ok(w) => {
                let stop_worker = stop.clone();
                let mail_worker = mailbox.clone();
                let gather_worker = gathering.clone();
                let expected = anchor.clone();
                let root_worker = path;
                let wake = ctx.clone();
                std::thread::spawn(move || {
                    let mut acc = Changes::default();
                    let mut burst: Option<(Instant, Instant)> = None;
                    let mut root_checked = Instant::now();
                    while !stop_worker.load(Relaxed) {
                        match event_rx.recv_timeout(Duration::from_millis(90)) {
                            Ok(batch) => {
                                if burst.is_none() {
                                    gather_worker.store(true, Relaxed);
                                    wake.request_repaint();
                                }
                                acc.add(batch);
                                let now = Instant::now();
                                burst = Some((burst.map_or(now, |(s, _)| s), now));
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                        let should_flush = acc.full
                            || acc.unavailable
                            || burst.is_some_and(|(s, last)| {
                                last.elapsed() >= QUIET || s.elapsed() >= BURST_LIMIT
                            });
                        if should_flush && !acc.empty() {
                            if let Ok(mut guard) = mail_worker.lock() {
                                guard.add(std::mem::take(&mut acc));
                                gather_worker.store(false, Relaxed);
                            }
                            burst = None;
                            wake.request_repaint();
                        }
                        if root_checked.elapsed() >= ROOT_CHECK_INTERVAL {
                            root_checked = Instant::now();
                            if !is_root(&root_worker, &expected) {
                                if let Ok(mut guard) = mail_worker.lock() {
                                    guard.add(Changes::unavailable());
                                    gather_worker.store(false, Relaxed);
                                }
                                wake.request_repaint();
                                break;
                            }
                        }
                    }
                });
                Some(w)
            }
            Err(_) => {
                if let Ok(mut guard) = mailbox.lock() {
                    *guard = Changes::unavailable();
                }
                None
            }
        };

        let status = if watcher.is_some() {
            Status::Resync
        } else {
            Status::Unavailable
        };
        Self {
            anchor,
            status,
            mailbox,
            stop,
            gathering,
            pending: Changes::default(),
            running: None,
            _watcher: watcher,
        }
    }

    pub fn collect(&mut self) {
        if let Ok(mut mail) = self.mailbox.lock() {
            self.pending.add(std::mem::take(&mut *mail));
        }
        if self.pending.unavailable {
            self.status = Status::Unavailable;
            self.running = None;
        } else if self.pending.full {
            self.status = Status::Resync;
        } else if !self.pending.empty() || self.gathering.load(Relaxed) {
            self.status = Status::Updating;
        }
    }

    pub fn request_full(&mut self) {
        if self.status != Status::Unavailable {
            self.pending.add(Changes::full());
            self.status = Status::Resync;
        }
    }

    pub fn update(&mut self, current: &Arc<Shared>, ctx: &Context) -> Option<Updated> {
        self.collect();
        if self.status == Status::Unavailable {
            return None;
        }
        let mut ready = None;
        if let Some(work) = &mut self.running {
            match work.receive.try_recv() {
                Ok(Some(updated)) => {
                    ready = Some(updated);
                    work.cancel = None;
                    self.running = None;
                    if self.pending.empty() && !self.gathering.load(Relaxed) {
                        self.status = Status::Watching;
                    }
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.running = None;
                    self.status = Status::Resync;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
        }
        if ready.is_none() && self.running.is_none() && !self.pending.empty() {
            let changes = std::mem::take(&mut self.pending);
            let (send, receive) = mpsc::channel();
            let stats = Arc::new(Stats::default());
            let cancel = stats.clone();
            let previous = current.clone();
            let expected = self.anchor.clone();
            let redraw = ctx.clone();
            std::thread::spawn(move || {
                let root = &expected.base;
                let result = (|| {
                    if !is_root(root, &expected) {
                        return None;
                    }
                    if !changes.full {
                        let old = previous.read().ok()?;
                        if let Some(fresh) =
                            scan::reconcile(root, &old, &changes.parents, &expected, &stats)
                        {
                            return Some((fresh, stats.clone()));
                        }
                    }
                    if stats.cancel.load(Relaxed) {
                        return None;
                    }
                    let table = Shared::default();
                    stats.errors.store(0, Relaxed);
                    stats.skipped.store(0, Relaxed);
                    if let Ok(mut issues) = stats.issues.lock() {
                        issues.clear();
                    }
                    let threads = std::thread::available_parallelism()
                        .map_or(4, usize::from)
                        .clamp(4, 12);
                    if !scan::scan_bound(root, &stats, threads, &table, Some(&expected))
                        || !is_root(root, &expected)
                    {
                        return None;
                    }
                    let tree = table.into_inner().ok()?;
                    (tree.complete && !stats.cancel.load(Relaxed)).then_some((tree, stats.clone()))
                })();
                let _ = send.send(result);
                redraw.request_repaint();
            });
            self.running = Some(Refresh {
                cancel: Some(cancel),
                receive,
            });
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if !self.pending.empty() {
            ctx.request_repaint();
        }
        ready
    }
}

pub fn current_anchor(path: &Path, data: &Shared) -> Option<Anchor> {
    let tree = data.try_read().ok()?;
    if !tree.complete {
        return None;
    }
    let anchor = tree.anchor.clone()?;
    (Anchor::capture(path).as_ref() == Some(&anchor)).then_some(anchor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_coalesce_and_overflow_at_max_parents() {
        let mut ch = Changes::default();
        assert!(ch.empty());
        let root = Path::new("/tmp/atlas-live-root");
        for i in 0..MAX_PARENTS {
            ch.record_path(root, &root.join(format!("d{i}")).join("file.bin"));
        }
        assert!(!ch.full);
        assert_eq!(ch.parents.len(), MAX_PARENTS);

        // Duplicate parent keeps it within limit.
        ch.record_path(root, &root.join("d0").join("other.bin"));
        assert!(!ch.full);
        assert_eq!(ch.parents.len(), MAX_PARENTS);

        // One more distinct parent crosses MAX_PARENTS and switches to full rescan.
        ch.record_path(root, &root.join("overflow").join("file.bin"));
        assert!(ch.full);
        assert!(ch.parents.is_empty());

        // Merging unavailable supersedes full.
        ch.add(Changes::unavailable());
        assert!(ch.unavailable);
        assert!(ch.parents.is_empty());
    }

    #[test]
    fn changes_record_path_filters_relative_parents() {
        let mut ch = Changes::default();
        let root = Path::new("/tmp/atlas-live-root");
        ch.record_path(root, &root.join("top.txt"));
        assert!(ch.parents.contains(Path::new("")));

        ch.record_path(root, &root.join("sub").join("nested.txt"));
        assert!(ch.parents.contains(Path::new("sub")));

        // Outside root is ignored.
        ch.record_path(root, Path::new("/var/other/file.txt"));
        assert_eq!(ch.parents.len(), 2);
        assert!(!ch.full);

        // Parent traversal triggers safe full rescan.
        ch.record_path(root, &root.join("sub/../escape.txt"));
        assert!(ch.full);
        assert!(ch.parents.is_empty());
    }
}
