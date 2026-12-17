//! Non-destructive, opt-in watcher for the currently selected local NTFS root.
use crate::{
    scan::{
        self,
        identity::{attributes, Anchor, Key},
        Shared, Stats, Tree,
    },
    ui::tr,
};
use eframe::egui::Context;
use std::{
    collections::BTreeSet,
    fs::OpenOptions,
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf},
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_IO_PENDING, ERROR_NOTIFY_ENUM_DIR, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Storage::FileSystem::*,
    System::{
        Threading::{CreateEventW, ResetEvent, WaitForSingleObject},
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
};

const MAX_PARENTS: usize = 512;
const QUIET: Duration = Duration::from_millis(230);
const BURST_LIMIT: Duration = Duration::from_millis(780);

#[derive(Default)]
pub struct Changes {
    pub parents: BTreeSet<PathBuf>,
    pub full: bool,
    pub unavailable: bool,
}
impl Changes {
    pub fn empty(&self) -> bool {
        !self.full && !self.unavailable && self.parents.is_empty()
    }
    pub fn add(&mut self, other: Self) {
        self.full |= other.full;
        self.unavailable |= other.unavailable;
        if !self.full && !self.unavailable {
            self.parents.extend(other.parents);
            self.full = self.parents.len() > MAX_PARENTS;
        }
        if self.full || self.unavailable {
            self.parents.clear();
        }
    }
    pub fn full() -> Self {
        Self {
            full: true,
            ..Self::default()
        }
    }
    fn unavailable() -> Self {
        Self {
            unavailable: true,
            ..Self::default()
        }
    }
}

fn notifications(bytes: &[u8]) -> Option<Changes> {
    let mut changes = Changes::default();
    let mut rest = bytes;
    // FILE_NOTIFY_INFORMATION: NextEntryOffset, Action, FileNameLength,
    // then UTF-16 bytes. Unknown/malformed events trigger a safe full scan.
    loop {
        let next = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let action = u32::from_le_bytes(rest.get(4..8)?.try_into().ok()?);
        let len = u32::from_le_bytes(rest.get(8..12)?.try_into().ok()?) as usize;
        if !(1..=5).contains(&action) || len == 0 || !len.is_multiple_of(2) {
            return None;
        }
        let raw = rest.get(12..12 + len)?;
        let name = String::from_utf16(
            &raw.as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b))
                .collect::<Vec<_>>(),
        )
        .ok()?;
        let path = Path::new(&name);
        if name.contains(['\0', ':', '/'])
            || path
                .components()
                .any(|p| !matches!(p, Component::Normal(_)))
        {
            return None;
        }
        changes.parents.insert(path.parent()?.to_path_buf());
        if changes.parents.len() > MAX_PARENTS {
            return Some(Changes::full());
        }
        if next == 0 {
            break;
        }
        if next < 12 + len || !next.is_multiple_of(4) {
            return None;
        }
        rest = rest.get(next..)?;
    }
    Some(changes)
}

struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: Event owns one successfully created event handle.
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct Outstanding {
    handle: HANDLE,
    data: *mut OVERLAPPED,
    active: bool,
}
impl Drop for Outstanding {
    fn drop(&mut self) {
        if self.active {
            let mut count = 0;
            // SAFETY: pending guard drops before the still-live request,
            // aligned buffer and handle, including on unwind.
            unsafe {
                CancelIoEx(self.handle, self.data);
                GetOverlappedResult(self.handle, self.data, &mut count, 1);
            }
        }
    }
}

fn is_root(path: &Path, anchor: &Anchor) -> bool {
    Anchor::capture(path).as_ref() == Some(anchor)
}

fn watch(
    path: &Path,
    anchor: &Anchor,
    cancelled: &AtomicBool,
    publish: impl Fn(Changes),
    dirtied: impl Fn(),
) -> io::Result<()> {
    let folder = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OVERLAPPED,
        )
        .open(path)?;
    let key = Key::read(&folder)?;
    if anchor.chain.last() != Some(&key) || !anchor.matches(path, &folder) || !is_root(path, anchor)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // SAFETY: request a process-local unnamed manual-reset event without custom security or an initial signal.
    let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    let event = Event(event);
    let raw = folder.as_raw_handle();
    let mut buffer = vec![0u32; 16384];
    let mut pending = Changes::default();
    let mut burst: Option<(Instant, Instant)> = None;
    let mut root_checked = Instant::now();
    let mut first = true;
    while !cancelled.load(Relaxed) {
        // SAFETY: valid event handle, currently no outstanding I/O.
        if unsafe { ResetEvent(event.0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut request = OVERLAPPED {
            hEvent: event.0,
            ..OVERLAPPED::default()
        };
        // SAFETY: directory, aligned buffer and OVERLAPPED remain live until
        // the request completes or cancellation has been drained below.
        let queued = unsafe {
            ReadDirectoryChangesW(
                raw,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 4) as u32,
                1,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_ATTRIBUTES
                    | FILE_NOTIFY_CHANGE_SECURITY,
                ptr::null_mut(),
                &mut request,
                None,
            )
        };
        if queued == 0 && io::Error::last_os_error().raw_os_error() != Some(ERROR_IO_PENDING as i32)
        {
            return Err(io::Error::last_os_error());
        }
        let mut outstanding = Outstanding {
            handle: raw,
            data: &mut request,
            active: true,
        };
        if first {
            // The ordinary scan started before notifications were installed.
            // One full reconciliation closes this enrollment gap.
            first = false;
            publish(Changes::full());
        }
        let mut returned = 0;
        loop {
            // SAFETY: all request resources are live; on cancellation we wait
            // for completion before releasing anything associated with it.
            let signaled = unsafe { WaitForSingleObject(event.0, 90) };
            if signaled == WAIT_OBJECT_0 {
                // SAFETY: the event identifies this exact outstanding I/O.
                let ready = unsafe { GetOverlappedResult(raw, outstanding.data, &mut returned, 0) };
                outstanding.active = false;
                if ready == 0
                    && io::Error::last_os_error().raw_os_error()
                        != Some(ERROR_NOTIFY_ENUM_DIR as i32)
                {
                    return Err(io::Error::last_os_error());
                }
                break;
            }
            if burst.is_some_and(|(start, last)| {
                last.elapsed() >= QUIET || start.elapsed() >= BURST_LIMIT
            }) {
                publish(std::mem::take(&mut pending));
                burst = None;
            }
            let root_ok = if root_checked.elapsed() >= Duration::from_secs(1) {
                root_checked = Instant::now();
                is_root(path, anchor)
            } else {
                true
            };
            if cancelled.load(Relaxed) || !root_ok || signaled != WAIT_TIMEOUT {
                return if cancelled.load(Relaxed) {
                    Ok(())
                } else {
                    Err(io::ErrorKind::NotFound.into())
                };
            }
        }
        if burst.is_none() {
            dirtied();
        }
        let count = returned as usize;
        // SAFETY: u32 buffer is initialized, and we read at most its byte size.
        let bytes =
            unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), buffer.len() * 4) };
        pending.add(
            bytes
                .get(..count)
                .and_then(notifications)
                .unwrap_or_else(Changes::full),
        );
        let now = Instant::now();
        burst = Some((burst.map_or(now, |(start, _)| start), now));
        if pending.full || burst.is_some_and(|(start, _)| start.elapsed() >= BURST_LIMIT) {
            publish(std::mem::take(&mut pending));
            burst = None;
        }
    }
    Ok(())
}

pub struct Session {
    pub anchor: Anchor,
    mailbox: Arc<Mutex<Changes>>,
    stop: Arc<AtomicBool>,
    gathering: Arc<AtomicBool>,
    pending: Changes,
    running: Option<Refresh>,
    pub status: Status,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Watching,
    Updating,
    Resync,
    Unavailable,
    Incomplete,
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
            Self::Incomplete => tr(
                "Some paths could not be verified; use F5",
                "Alguns caminhos não puderam ser verificados; use F5",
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
        if let Some(c) = &self.cancel {
            c.cancel.store(true, Relaxed);
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}
impl Session {
    pub fn start(path: PathBuf, anchor: Anchor, ctx: &Context) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let mailbox = Arc::new(Mutex::new(Changes::default()));
        let signal = stop.clone();
        let receive = mailbox.clone();
        let ctx = ctx.clone();
        let expected = anchor.clone();
        let gathering = Arc::new(AtomicBool::new(false));
        let worker_gathering = gathering.clone();
        std::thread::spawn(move || {
            let publish = |change: Changes| {
                if let Ok(mut q) = receive.lock() {
                    q.add(change);
                    worker_gathering.store(false, Relaxed);
                }
                ctx.request_repaint();
            };
            if watch(&path, &expected, &signal, publish, || {
                worker_gathering.store(true, Relaxed);
                ctx.request_repaint();
            })
            .is_err()
                && !signal.load(Relaxed)
            {
                publish(Changes::unavailable());
            }
        });
        Self {
            anchor,
            mailbox,
            stop,
            gathering,
            pending: Changes::default(),
            running: None,
            status: Status::Resync,
        }
    }

    pub fn collect(&mut self) {
        if let Ok(mut m) = self.mailbox.lock() {
            self.pending.add(std::mem::take(&mut *m));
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
                    let incomplete = updated.1.errors.load(Relaxed) > 0
                        || updated
                            .0
                            .branches
                            .iter()
                            .skip(scan::ROOT)
                            .any(|b| !b.fully_enumerated);
                    ready = Some(updated);
                    work.cancel = None;
                    self.running = None;
                    if self.pending.empty() && !self.gathering.load(Relaxed) {
                        self.status = if incomplete {
                            Status::Incomplete
                        } else {
                            Status::Watching
                        };
                    }
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.running = None;
                    self.status = Status::Incomplete;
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
                        .min(10);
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
    let handle = attributes(path).ok()?;
    (anchor.matches(path, &handle) && anchor.chain.last() == Some(&Key::read(&handle).ok()?))
        .then_some(anchor)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_thousand_native_changes_reconcile_to_full_scan_even_after_lost_events() {
        use std::{
            collections::BTreeMap,
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let working = std::env::current_dir().unwrap();
        let name = format!(
            "atlas-check-live-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = working.join(&name);
        fs::create_dir(&root).unwrap();
        let a = root.join("one");
        let b = root.join("two");
        let quiet = root.join("unchanged");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        fs::create_dir(&quiet).unwrap();
        fs::write(a.join("anchor.bin"), [6; 4096]).unwrap();
        fs::hard_link(a.join("anchor.bin"), quiet.join("alias.bin")).unwrap();

        let base = Shared::default();
        scan::scan(&root, &Stats::default(), 2, &base);
        let anchor = base.read().unwrap().anchor.clone().unwrap();
        let (send, receive) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let thread_root = root.clone();
        let watcher_anchor = anchor.clone();
        let watcher = std::thread::spawn(move || {
            watch(
                &thread_root,
                &watcher_anchor,
                &cancel,
                |change| {
                    let _ = send.send(change);
                },
                || {},
            )
        });
        assert!(receive.recv_timeout(Duration::from_secs(5)).unwrap().full);

        for i in 0..1000 {
            let path = a.join(format!("created-{i:04}.bin"));
            fs::write(&path, [i as u8; 4096]).unwrap();
            match i % 4 {
                0 => {}
                1 => fs::rename(path, a.join(format!("renamed-{i:04}.bin"))).unwrap(),
                2 => fs::rename(path, b.join(format!("moved-{i:04}.bin"))).unwrap(),
                _ => fs::remove_file(path).unwrap(),
            }
        }
        fs::remove_file(a.join("anchor.bin")).unwrap();
        let mut received = receive.recv_timeout(Duration::from_secs(5)).unwrap();
        while let Ok(other) = receive.recv_timeout(Duration::from_millis(350)) {
            received.add(other);
        }
        stop.store(true, Relaxed);
        assert!(watcher.join().unwrap().is_ok());
        assert!(
            received.full
                || (received.parents.contains(Path::new("one"))
                    && received.parents.contains(Path::new("two")))
        );

        let parents = [PathBuf::from("one"), PathBuf::from("two")]
            .into_iter()
            .collect();
        let incremental = scan::reconcile(
            &root,
            &base.read().unwrap(),
            &parents,
            &anchor,
            &Stats::default(),
        )
        .unwrap();
        let complete = Shared::default();
        scan::scan(&root, &Stats::default(), 4, &complete);

        let paths = |table: &Tree| {
            let mut items = BTreeMap::new();
            for (dir, branch) in table.branches.iter().enumerate() {
                let folder = crate::map::path_of(table, Path::new(""), dir);
                for item in &branch.nodes {
                    items.insert(
                        folder.join(item.name.as_ref()),
                        (item.dir != 0, item.allocated, item.identity),
                    );
                }
            }
            items
        };
        let truth = complete.read().unwrap();
        assert_eq!(
            (incremental.size, incremental.files),
            (truth.size, truth.files)
        );
        assert_eq!(paths(&incremental), paths(&truth));
        // Growing a file via an alias in a different subtree invalidates
        // metadata from an otherwise untouched sibling branch.
        fs::write(a.join("new-hardlink.bin"), [8; 4096]).unwrap();
        fs::hard_link(a.join("new-hardlink.bin"), quiet.join("grow-alias.bin")).unwrap();
        let with_links = Shared::default();
        scan::scan(&root, &Stats::default(), 2, &with_links);
        fs::write(quiet.join("grow-alias.bin"), vec![7; 65_536]).unwrap();
        let only_quiet = [PathBuf::from("unchanged")].into_iter().collect();
        assert!(scan::reconcile(
            &root,
            &with_links.read().unwrap(),
            &only_quiet,
            &anchor,
            &Stats::default(),
        )
        .is_none());
        let full_with_growth = Shared::default();
        scan::scan(&root, &Stats::default(), 2, &full_with_growth);
        let updated_truth = full_with_growth.read().unwrap();
        assert!(updated_truth.size > truth.size);
        assert_eq!(
            paths(&updated_truth)[Path::new("one/new-hardlink.bin")].1,
            paths(&updated_truth)[Path::new("unchanged/grow-alias.bin")].1,
        );
        // Inject a missing-event/overflow notice, then let the actual session
        // use its full scanner instead of trusting the now incomplete queue.
        let mut session = Session {
            anchor,
            mailbox: Arc::new(Mutex::new(Changes::full())),
            stop: Arc::new(AtomicBool::new(false)),
            gathering: Arc::new(AtomicBool::new(false)),
            pending: Changes::default(),
            running: None,
            status: Status::Watching,
        };
        let base = Arc::new(base);
        let ctx = Context::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        let recovered = loop {
            if let Some((tree, _)) = session.update(&base, &ctx) {
                break tree;
            }
            assert!(Instant::now() < deadline, "full fallback timed out");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(
            (recovered.size, recovered.files),
            (updated_truth.size, updated_truth.files)
        );
        assert_eq!(paths(&recovered), paths(&updated_truth));

        let local = fs::canonicalize(&root).unwrap();
        assert_eq!(
            local.parent(),
            Some(fs::canonicalize(working).unwrap().as_path())
        );
        assert_eq!(local.file_name().unwrap(), name.as_str());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn event_parser_recovers_both_rename_parents_and_overflow() {
        let notification = |action: u32, name: &str, has_more: bool| {
            let encoded: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let size = (12 + encoded.len()).next_multiple_of(4);
            let mut out = Vec::new();
            out.extend_from_slice(&(if has_more { size as u32 } else { 0 }).to_le_bytes());
            out.extend_from_slice(&action.to_le_bytes());
            out.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
            out.extend_from_slice(&encoded);
            out.resize(size, 0);
            out
        };
        let a = [
            notification(4, r"old\file", true),
            notification(5, r"new\file", false),
        ]
        .concat();
        assert_eq!(
            notifications(&a).unwrap().parents,
            [PathBuf::from("old"), PathBuf::from("new")]
                .into_iter()
                .collect()
        );
        assert!(notifications(&[]).is_none());
        assert!(notifications(&notification(1, r"..\file", false)).is_none());
        let mut many = Changes::default();
        for i in 0..=MAX_PARENTS {
            many.add(Changes {
                parents: [PathBuf::from(i.to_string())].into_iter().collect(),
                ..Changes::default()
            });
        }
        assert!(many.full && many.parents.is_empty());
    }
}
