//! Optional one-snapshot cache for the last completed local NTFS scan.
//! A decoded cache is a painting input only: it never reaches live selection,
//! global search, Explorer actions, or removal verification.
#[cfg(not(test))]
use crate::ui::settings_path;
use crate::{
    map::Map,
    scan::{
        identity::{Anchor, Key},
        Branch, Node, Tree, ROOT,
    },
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::{Arc, Mutex},
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        GetDriveTypeW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
    },
    System::WindowsProgramming::DRIVE_FIXED,
};

const MAGIC: &[u8] = b"ATL-CACHE-1\n";
const MAX_BYTES: usize = 72 * 1024 * 1024;
const MAX_NODES: usize = 1_000_000;
const MAX_BRANCHES: usize = 1_000_002;
const MAX_NAME: usize = 1024;
const MAX_BINDING: usize = 131_072;

const SNAPSHOT: &str = "scan-cache-v1.bin";
const PREFERENCE: &str = "scan-cache-enabled.txt";
const HISTORY: &str = "history-v1.bin";
const HISTORY_PREF: &str = "history-enabled-v1.txt";
const LEASE: &str = "scan-cache-v1.lock";
const PENDING_PREFIX: &str = "atlas-cache-v1-";

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn is_regular(file: &File) -> io::Result<()> {
    let meta = file.metadata()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(invalid());
    }
    Ok(())
}

fn is_single_link(file: &File) -> io::Result<()> {
    is_regular(file)?;
    let mut identity = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the open handle and fixed size output live through the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut identity) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if identity.nNumberOfLinks != 1 {
        return Err(invalid());
    }
    Ok(())
}

struct Store {
    root: PathBuf,
    // Directory pins deny replacement/rename while files are in use. The
    // Windows share denial on the lease is retained across Atlas processes.
    _directories: Vec<File>,
    _lease: File,
}

impl Store {
    fn open(root: &Path, create: bool, create_lease: bool) -> io::Result<Self> {
        if !root.is_absolute()
            || !matches!(root.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            || root.components().skip(2).any(|part| match part {
                Component::Normal(n) => n
                    .to_str()
                    .is_none_or(|s| s.contains(':') || s.ends_with([' ', '.'])),
                _ => true,
            })
        {
            return Err(invalid());
        }
        let disk = root.ancestors().last().ok_or_else(invalid)?;
        let wide: Vec<u16> = disk.as_os_str().encode_wide().chain([0]).collect();
        // Reject redirected network and removable stores before opening them.
        if unsafe { GetDriveTypeW(wide.as_ptr()) } != DRIVE_FIXED {
            return Err(invalid());
        }
        let parent = root.parent().ok_or_else(invalid)?;
        let parent_anchor = Anchor::capture(parent).ok_or_else(invalid)?;
        let chain: Vec<_> = parent.ancestors().collect();
        if chain.len() != parent_anchor.chain.len() {
            return Err(invalid());
        }
        let mut directories = Vec::with_capacity(chain.len() + 1);
        for (path, key) in chain.into_iter().rev().zip(&parent_anchor.chain) {
            let f = Self::pin(path)?;
            if Key::read(&f)? != *key || !parent_anchor.matches(path, &f) {
                return Err(invalid());
            }
            directories.push(f);
        }
        let target = match Self::pin(root) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && create => {
                // Create only our own leaf, under the actively pinned local
                // AppData directory, never a redirected layout.
                fs::create_dir(root)?;
                Self::pin(root)?
            }
            result => result?,
        };
        let anchor = Anchor::capture(root).ok_or_else(invalid)?;
        if anchor.chain.get(..directories.len()) != Some(parent_anchor.chain.as_slice())
            || anchor.chain.last() != Some(&Key::read(&target)?)
            || !anchor.matches(root, &target)
        {
            return Err(invalid());
        }
        directories.push(target);

        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .create(create_lease)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(root.join(LEASE))?;
        is_regular(&lease)?;
        Ok(Self {
            root: root.to_owned(),
            _directories: directories,
            _lease: lease,
        })
    }

    fn pin(path: &Path) -> io::Result<File> {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        if !Key::read(&file)?.directory {
            return Err(invalid());
        }
        Ok(file)
    }

    fn read(&self, name: &str) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.root.join(name))?;
        is_single_link(&file)?;
        Ok(file)
    }

    fn enabled(&self, pref: &str) -> bool {
        let Ok(file) = self.read(pref) else {
            return false;
        };
        let mut reply = Vec::new();
        file.take(5).read_to_end(&mut reply).is_ok() && reply == b"on\n"
    }

    fn write_checked(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        // Reopening a regular, single-link file by name inside the pinned
        // directory and then mutating only its exclusive handle avoids
        // following a substituted link. An interrupted write is rejected by
        // the exact preference format or the snapshot checksum.
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.root.join(name))?;
        is_single_link(&file)?;
        file.set_len(0)?;
        file.write_all(bytes)?;
        file.sync_all()
    }

    fn write_preference(&self, enabled: bool) -> io::Result<()> {
        self.write_checked(PREFERENCE, if enabled { b"on\n" } else { b"off\n" })
    }

    fn clear_snapshots(&self) -> io::Result<()> {
        fn remove_owned(path: &Path) -> io::Result<()> {
            match fs::remove_file(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        }

        remove_owned(&self.root.join(SNAPSHOT))?;
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|n| owned_pending_name(n)) else {
                continue;
            };
            // Ignore lookalikes not carrying the cache header. Refuse to
            // follow links even when their leaf name happens to match.
            let file = self.read(name)?;
            let mut header = Vec::new();
            file.take(MAGIC.len() as u64).read_to_end(&mut header)?;
            if MAGIC.starts_with(&header) {
                remove_owned(&entry.path())?;
            }
        }
        Ok(())
    }
}

fn clear_history_file(store: &Store) -> io::Result<()> {
    // Only this exact app-owned filename is cleared. Never enumerate source roots.
    match fs::remove_file(store.root.join(HISTORY)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn owned_pending_name(name: &str) -> bool {
    let Some(filename) = name.strip_suffix(".tmp") else {
        return false;
    };
    if let Some((nonce, pid)) = filename
        .strip_prefix(PENDING_PREFIX)
        .and_then(|s| s.split_once('-'))
    {
        return nonce.len() == 32
            && pid.len() == 8
            && nonce
                .bytes()
                .chain(pid.bytes())
                .all(|b| b.is_ascii_hexdigit());
    }
    // Alpha.1 used a decimal process id and UNIX timestamp in nanoseconds.
    let Some((pid, nonce)) = filename
        .strip_prefix("scan-cache-")
        .and_then(|s| s.split_once('-'))
    else {
        return false;
    };
    pid.parse::<u32>()
        .is_ok_and(|v| v > 0 && v.to_string() == pid)
        && nonce
            .parse::<u128>()
            .is_ok_and(|v| v >= 1_000_000_000_000_000_000 && v.to_string() == nonce)
}

#[derive(Default)]
struct State {
    enabled: bool,
    generation: u64,
    history: bool,
    history_generation: u64,
    store: Option<Arc<Store>>,
}

#[derive(Clone)]
pub struct Cache {
    root: Option<PathBuf>,
    state: Arc<Mutex<State>>,
}

pub struct Preview {
    pub map: Map,
    pub bytes: u64,
    pub saved: i64,
}

impl Cache {
    pub fn new() -> Self {
        #[cfg(not(test))]
        let root = settings_path().and_then(|p| {
            let apparent = p.parent()?;
            let profile = PathBuf::from(std::env::var_os("USERPROFILE")?);
            let expected = profile.join("AppData").join("Local").join("Atlas");
            apparent
                .as_os_str()
                .eq_ignore_ascii_case(expected.as_os_str())
                .then(|| apparent.to_owned())
        });
        #[cfg(test)]
        let root = None;
        Self::at(root)
    }

    fn at(root: Option<PathBuf>) -> Self {
        let store = root
            .as_deref()
            .and_then(|p| Store::open(p, false, false).ok())
            .map(Arc::new);
        let enabled = store.as_ref().is_some_and(|s| s.enabled(PREFERENCE));
        let history = store.as_ref().is_some_and(|s| s.enabled(HISTORY_PREF));
        Self {
            root,
            state: Arc::new(Mutex::new(State {
                enabled,
                store,
                generation: 0,
                history,
                history_generation: 0,
            })),
        }
    }

    fn acquire(&self, s: &mut State, create: bool) -> io::Result<Arc<Store>> {
        if let Some(store) = &s.store {
            return Ok(store.clone());
        }
        let path = self.root.as_deref().ok_or(io::ErrorKind::NotFound)?;
        let store = Arc::new(Store::open(path, create, true)?);
        s.store = Some(store.clone());
        Ok(store)
    }

    pub fn history_ticket(&self) -> Option<u64> {
        let state = self.state.lock().ok()?;
        (state.history && state.store.is_some()).then_some(state.history_generation)
    }
    pub fn set_history(&self, enabled: bool) -> io::Result<()> {
        let mut s = self.state.lock().map_err(|_| io::ErrorKind::Other)?;
        s.history_generation = s.history_generation.wrapping_add(1);
        s.history = false;
        let store = self.acquire(&mut s, enabled)?;
        let result = store.write_checked(HISTORY_PREF, if enabled { b"on\n" } else { b"off\n" });
        if !enabled {
            return result.and(clear_history_file(&store));
        }
        result?;
        s.history = true;
        Ok(())
    }
    pub fn clear_history(&self) -> io::Result<()> {
        let mut s = self.state.lock().map_err(|_| io::ErrorKind::Other)?;
        s.history_generation = s.history_generation.wrapping_add(1);
        match self.acquire(&mut s, false) {
            Ok(store) => clear_history_file(&store),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }
    pub fn read_history(&self) -> io::Result<Vec<u8>> {
        let s = self.state.lock().map_err(|_| io::ErrorKind::Other)?;
        if !s.history {
            return Ok(Vec::new());
        }
        let store = s.store.as_ref().ok_or(io::ErrorKind::NotFound)?;
        let f = match store.read(HISTORY) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let max = crate::history::MAX_BYTES;
        let size = usize::try_from(f.metadata()?.len()).map_err(|_| invalid())?;
        if size > max {
            return Err(invalid());
        }
        let mut bytes = Vec::with_capacity(size);
        f.take((max + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() != size {
            return Err(invalid());
        }
        Ok(bytes)
    }
    pub fn write_history(&self, ticket: u64, bytes: &[u8]) -> io::Result<()> {
        let s = self.state.lock().map_err(|_| io::ErrorKind::Other)?;
        if !s.history || s.history_generation != ticket || bytes.len() > crate::history::MAX_BYTES {
            return Err(invalid());
        }
        s.store
            .as_ref()
            .ok_or(io::ErrorKind::NotFound)?
            .write_checked(HISTORY, bytes)
    }

    pub fn ticket(&self) -> Option<u64> {
        let s = self.state.lock().ok()?;
        (s.enabled && s.store.is_some()).then_some(s.generation)
    }

    pub fn set_enabled(&self, enabled: bool) -> io::Result<()> {
        let mut s = self.state.lock().map_err(|_| io::ErrorKind::Other)?;
        let store = self.acquire(&mut s, enabled)?;
        s.generation = s.generation.wrapping_add(1);
        s.enabled = false;
        if !enabled {
            // Even if disk permissions unexpectedly change, stop the live
            // process from saving as soon as the user disables the cache.
            let saved = store.write_preference(false);
            let cleared = store.clear_snapshots();
            return saved.and(cleared);
        }
        store.write_preference(true)?;
        s.enabled = true;
        Ok(())
    }

    // A removed path must not come back from a prior preview. Invalidate
    // pending writes as well. A new generation belongs to a later operation.
    pub fn expire(&self, ticket: u64) {
        let Ok(mut s) = self.state.lock() else { return };
        if !s.enabled || s.generation != ticket {
            return;
        }
        s.generation = s.generation.wrapping_add(1);
        if let Some(store) = s.store.as_ref() {
            if store.clear_snapshots().is_err() {
                s.enabled = false;
            }
        }
    }

    pub fn clear(&self) -> io::Result<()> {
        let mut s = self.state.lock().map_err(|_| io::ErrorKind::Other)?;
        s.generation = s.generation.wrapping_add(1);
        match self.acquire(&mut s, false) {
            Ok(store) => store.clear_snapshots(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub fn load(&self, ticket: u64, root: &Path, previous: Option<&Anchor>) -> Option<Preview> {
        let store = {
            let s = self.state.lock().ok()?;
            if !s.enabled || s.generation != ticket {
                return None;
            }
            s.store.clone()?
        };
        let anchor = Anchor::capture(root)?;
        if previous.is_some_and(|p| p != &anchor) {
            return None;
        }
        let binding = anchor.cache_binding()?;
        let file = store.read(SNAPSHOT).ok()?;
        let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
        if len > MAX_BYTES {
            return None;
        }
        let mut bytes = Vec::with_capacity(len);
        file.take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        let (tree, saved) = decode(&bytes, &binding)?;
        if self.ticket()? != ticket || Anchor::capture(root).as_ref() != Some(&anchor) {
            return None;
        }
        let mut map = Map::default();
        map.snapshot(&tree);
        Some(Preview {
            bytes: tree.size,
            saved,
            map,
        })
    }

    pub fn save(&self, ticket: u64, tree: &Tree, cancelled: impl Fn() -> bool) -> Option<()> {
        if self.ticket()? != ticket || !tree.complete || cancelled() {
            return None;
        }
        let binding = tree.anchor.as_ref()?.cache_binding()?;
        let bytes = encode(tree, &binding, crate::search::reference_time(), &cancelled)?;
        // Serialize the checked handle write with Clear and opt-out. Neither
        // a later process nor an older ticket can repopulate an erased cache.
        let s = self.state.lock().ok()?;
        if !s.enabled || s.generation != ticket || cancelled() {
            return None;
        }
        s.store.as_ref()?.write_checked(SNAPSHOT, &bytes).ok()
    }
}

fn checksum(bytes: &[u8]) -> u64 {
    // Detect accidental damage; never use this checksum as authentication.
    bytes.iter().fold(14695981039346656037, |acc, b| {
        (acc ^ u64::from(*b)).wrapping_mul(1099511628211)
    })
}

fn word(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn integer(out: &mut Vec<u8>, value: usize) -> Option<()> {
    out.extend_from_slice(&u32::try_from(value).ok()?.to_le_bytes());
    Some(())
}
fn encode(
    tree: &Tree,
    binding: &[u8],
    saved: i64,
    cancelled: &impl Fn() -> bool,
) -> Option<Vec<u8>> {
    if binding.len() > MAX_BINDING || tree.branches.len() > MAX_BRANCHES || tree.size == 0 {
        return None;
    }
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    word(&mut out, u64::try_from(saved).ok()?);
    word(&mut out, tree.size);
    word(&mut out, tree.files);
    integer(&mut out, binding.len())?;
    out.extend_from_slice(binding);
    integer(&mut out, tree.branches.len())?;
    let mut total = 0usize;
    for b in &tree.branches {
        if cancelled() {
            return None;
        }
        total = total.checked_add(b.nodes.len())?;
        if total > MAX_NODES {
            return None;
        }
        integer(&mut out, b.nodes.len())?;
        for n in &b.nodes {
            if n.name.len() > MAX_NAME || out.len() >= MAX_BYTES - MAX_NAME - 64 {
                return None;
            }
            integer(&mut out, n.name.len())?;
            out.extend_from_slice(n.name.as_bytes());
            word(&mut out, n.size);
            word(&mut out, n.files);
            word(&mut out, n.identity);
            integer(&mut out, n.dir)?;
        }
    }
    let result = checksum(&out);
    word(&mut out, result);
    Some(out)
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (h, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(h)
    }
    fn word(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn integer(&mut self) -> Option<usize> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?) as usize)
    }
}

fn decode(bytes: &[u8], binding: &[u8]) -> Option<(Tree, i64)> {
    if bytes.len() > MAX_BYTES || bytes.len() < MAGIC.len() + 36 {
        return None;
    }
    let (payload, trailer) = bytes.split_at(bytes.len() - 8);
    if u64::from_le_bytes(trailer.try_into().ok()?) != checksum(payload) {
        return None;
    }
    let mut input = Reader(payload.strip_prefix(MAGIC)?);
    let saved = i64::try_from(input.word()?).ok()?;
    if saved <= 116_444_736_000_000_000
        || saved > crate::search::reference_time().saturating_add(36_000_000_000)
    {
        return None;
    }
    let size = input.word()?;
    let files = input.word()?;
    let n = input.integer()?;
    if n > MAX_BINDING || input.take(n)? != binding {
        return None;
    }
    let count = input.integer()?;
    if !(ROOT + 1..=MAX_BRANCHES).contains(&count) || count > input.0.len() / 4 {
        return None;
    }
    let mut branches = Vec::with_capacity(count);
    let mut total = 0usize;
    for index in 0..count {
        let amount = input.integer()?;
        total = total.checked_add(amount)?;
        if total > MAX_NODES || amount > input.0.len() / 32 || index < ROOT && amount != 0 {
            return None;
        }
        let mut nodes = Vec::with_capacity(amount);
        for _ in 0..amount {
            let len = input.integer()?;
            if len > MAX_NAME {
                return None;
            }
            let name = std::str::from_utf8(input.take(len)?).ok()?;
            if name.is_empty()
                || name == "."
                || name == ".."
                || name.contains(['/', '\\', '\0', ':'])
            {
                return None;
            }
            let size = input.word()?;
            let files = input.word()?;
            let identity = input.word()?;
            let dir = input.integer()?;
            if dir != 0 && (dir <= index || dir >= count) {
                return None;
            }
            if dir == 0 && files != 1 {
                return None;
            }
            nodes.push(Node {
                name: name.into(),
                size,
                files,
                identity,
                dir,
                ..Node::default()
            });
        }
        branches.push(Branch {
            nodes,
            ..Branch::default()
        });
    }
    if !input.0.is_empty() {
        return None;
    }

    // Validate edges and totals independently of storage integrity. Cached
    // Tree has no Anchor and is never marked complete.
    let mut totals = vec![(0u64, 0u64); count];
    for d in (ROOT..count).rev() {
        for slot in 0..branches[d].nodes.len() {
            let n = &branches[d].nodes[slot];
            let (dir, bytes, files) = (n.dir, n.size, n.files);
            if dir > 0
                && (totals[dir] != (bytes, files)
                    || branches[dir].parent.replace((d, slot)).is_some())
            {
                return None;
            }
            totals[d].0 = totals[d].0.checked_add(bytes)?;
            totals[d].1 = totals[d].1.checked_add(files)?;
        }
    }
    if totals[ROOT] != (size, files)
        || size == 0
        || branches
            .iter()
            .skip(ROOT + 1)
            .any(|b| b.parent.is_none() && !b.nodes.is_empty())
    {
        return None;
    }
    let tree = Tree {
        size,
        files,
        branches,
        ..Tree::default()
    };
    Some((tree, saved))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    fn tree() -> Tree {
        let mut t = Tree {
            complete: true,
            size: 4096,
            files: 2,
            ..Tree::default()
        };
        t.branches.resize_with(3, Branch::default);
        t.branches[1].nodes.push(Node {
            name: "Folder".into(),
            dir: 2,
            size: 4096,
            files: 2,
            ..Node::default()
        });
        t.branches[2].nodes.extend([
            Node {
                name: "a.txt".into(),
                size: 4096,
                files: 1,
                ..Node::default()
            },
            Node {
                name: "zero.txt".into(),
                files: 1,
                ..Node::default()
            },
        ]);
        t
    }
    #[test]
    fn round_trip_does_not_create_live_removal_evidence() {
        let data = encode(&tree(), b"scan-root", 116_444_736_000_000_015, &|| false).unwrap();
        let (decoded, time) = decode(&data, b"scan-root").unwrap();
        assert!(!decoded.complete && decoded.anchor.is_none());
        assert_eq!(
            (decoded.size, decoded.files, time),
            (4096, 2, 116_444_736_000_000_015)
        );
        assert_eq!(decoded.branches[2].parent, Some((1, 0)));
    }
    #[test]
    fn opt_in_cache_can_be_reopened_cleared_and_cannot_resave_stale_ticket() {
        let working = std::env::current_dir().unwrap();
        let name = format!(
            "atlas-check-cache-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let fixture = working.join(&name);
        let source = fixture.join("source");
        fs::create_dir(&fixture).unwrap();
        fs::create_dir(&source).unwrap();
        let settings = fixture.join("settings");
        let cache = Cache::at(Some(settings.clone()));
        assert!(cache.ticket().is_none());
        cache.set_enabled(true).unwrap();
        let ticket = cache.ticket().unwrap();
        let mut t = tree();
        t.anchor = Anchor::capture(&source);
        assert!(cache.save(ticket, &t, || false).is_some());
        // Exercise replacement of an existing snapshot, not just first save.
        assert!(cache.save(ticket, &t, || false).is_some());
        let preview = cache.load(ticket, &source, t.anchor.as_ref()).unwrap();
        assert_eq!(preview.bytes, 4096);
        assert!(cache.load(ticket, &fixture, None).is_none());
        let second = Cache::at(Some(settings.clone()));
        assert!(second.ticket().is_none());
        assert!(second.clear().is_err());
        assert!(second.set_enabled(true).is_err());
        let pending = settings.join("atlas-cache-v1-01234567890123456789012345678901-00001234.tmp");
        fs::write(&pending, MAGIC).unwrap();
        let legacy = settings.join("scan-cache-321-1797400000000000000.tmp");
        let unrelated = settings.join("scan-cache-322-1797400000000000000.tmp");
        fs::write(&legacy, MAGIC).unwrap();
        fs::write(&unrelated, b"unrelated").unwrap();
        cache.clear().unwrap();
        assert!(!pending.exists() && !legacy.exists());
        assert_eq!(fs::read(&unrelated).unwrap(), b"unrelated");
        fs::remove_file(unrelated).unwrap();
        assert!(cache.load(ticket, &source, None).is_none());
        assert!(cache.save(ticket, &t, || false).is_none());
        let new_ticket = cache.ticket().unwrap();
        assert!(cache.save(new_ticket, &t, || false).is_some());
        cache.set_enabled(false).unwrap();
        assert!(cache.ticket().is_none());
        assert!(!settings.join(SNAPSHOT).exists());
        drop(cache);
        fs::write(
            settings.join(PREFERENCE),
            b"on\ntrailing bytes aren't a preference",
        )
        .unwrap();
        let restarted = Cache::at(Some(settings.clone()));
        assert!(restarted.ticket().is_none());
        drop(restarted);
        drop(second);
        let canonical = fs::canonicalize(&fixture).unwrap();
        assert_eq!(
            canonical.parent(),
            Some(fs::canonicalize(working).unwrap().as_path())
        );
        assert_eq!(canonical.file_name().unwrap(), name.as_str());
        fs::remove_file(settings.join(PREFERENCE)).unwrap();
        fs::remove_file(settings.join(LEASE)).unwrap();
        fs::remove_dir(settings).unwrap();
        fs::remove_dir(source).unwrap();
        fs::remove_dir(fixture).unwrap();
    }

    #[test]
    fn cache_store_refuses_a_reparse_path_without_writing_to_destination() {
        let working = std::env::current_dir().unwrap();
        let name = format!(
            "atlas-check-cache-link-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let fixture = working.join(&name);
        fs::create_dir(&fixture).unwrap();
        let other = fixture.join("external");
        fs::create_dir(&other).unwrap();
        let link = fixture.join("junction");
        let status = std::process::Command::new("powershell.exe").args([
            "-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:ATLAS_CACHE_LINK -Target $env:ATLAS_CACHE_TARGET | Out-Null",
        ]).env("ATLAS_CACHE_LINK", &link).env("ATLAS_CACHE_TARGET", &other).status().unwrap();
        assert!(status.success());
        let cache = Cache::at(Some(link.clone()));
        assert!(cache.ticket().is_none());
        assert!(cache.set_enabled(true).is_err());
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
        let canonical = fs::canonicalize(&fixture).unwrap();
        assert_eq!(
            canonical.parent(),
            Some(fs::canonicalize(working).unwrap().as_path())
        );
        assert_eq!(canonical.file_name().unwrap(), name.as_str());
        fs::remove_dir(link).unwrap();
        let settings = fixture.join("settings");
        fs::create_dir(&settings).unwrap();
        let sentinel = other.join("sentinel.txt");
        fs::write(&sentinel, b"unaltered").unwrap();
        fs::hard_link(&sentinel, settings.join(PREFERENCE)).unwrap();
        let linked = Cache::at(Some(settings.clone()));
        assert!(linked.set_enabled(true).is_err());
        assert_eq!(fs::read(&sentinel).unwrap(), b"unaltered");
        drop(linked);
        fs::remove_file(settings.join(PREFERENCE)).unwrap();
        fs::remove_file(settings.join(LEASE)).unwrap();
        fs::remove_dir(settings).unwrap();
        fs::remove_file(sentinel).unwrap();
        fs::remove_dir(other).unwrap();
        fs::remove_dir(fixture).unwrap();
    }

    #[test]
    fn local_history_is_off_and_cannot_reappear_after_clear_or_opt_out() {
        let base = std::env::current_dir().unwrap();
        let name = format!(
            "atlas-check-history-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = base.join(&name);
        fs::create_dir(&root).unwrap();
        let settings = root.join("settings");
        let cache = Cache::at(Some(settings.clone()));
        assert!(cache.history_ticket().is_none());
        cache.set_history(true).unwrap();
        let first = cache.history_ticket().unwrap();
        assert!(cache.ticket().is_none());
        cache.write_history(first, b"synthetic metadata").unwrap();
        assert_eq!(cache.read_history().unwrap(), b"synthetic metadata");
        let concurrent = Cache::at(Some(settings.clone()));
        assert!(concurrent.history_ticket().is_none());
        assert!(concurrent.set_history(true).is_err());
        cache.clear_history().unwrap();
        assert!(cache.read_history().unwrap().is_empty());
        assert!(cache.write_history(first, b"stale metadata").is_err());
        let second = cache.history_ticket().unwrap();
        cache
            .write_history(second, b"synthetic metadata II")
            .unwrap();
        cache.set_history(false).unwrap();
        assert!(cache.history_ticket().is_none());
        assert!(cache.write_history(second, b"stale metadata").is_err());
        assert!(!settings.join(HISTORY).exists());
        assert!(!settings.join(SNAPSHOT).exists());
        drop(cache);
        drop(concurrent);
        let restarted = Cache::at(Some(settings.clone()));
        assert!(restarted.history_ticket().is_none());
        drop(restarted);
        let checked = fs::canonicalize(&root).unwrap();
        assert_eq!(
            checked.parent(),
            Some(fs::canonicalize(&base).unwrap().as_path())
        );
        assert_eq!(checked.file_name().unwrap(), name.as_str());
        fs::remove_file(settings.join(LEASE)).unwrap();
        fs::remove_file(settings.join(HISTORY_PREF)).unwrap();
        fs::remove_dir(settings).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn legacy_cleanup_matches_only_known_owned_names() {
        assert!(owned_pending_name("scan-cache-321-1797400000000000000.tmp"));
        assert!(owned_pending_name(
            "atlas-cache-v1-01234567890123456789012345678901-00001234.tmp"
        ));
        for rejected in [
            "scan-cache-0-1797400000000000000.tmp",
            "scan-cache-00321-1797400000000000000.tmp",
            "scan-cache-321-example.tmp",
            "scan-cache-321-1.tmp",
            "scan-cache-321-1797400000000000000.tmp.bak",
            "atlas-cache-v1-01234567890123456789012345678901-0000123z.tmp",
        ] {
            assert!(!owned_pending_name(rejected), "{rejected}");
        }
    }

    #[test]
    fn corrupt_wrong_volume_cancelled_and_unknown_version_are_not_loaded() {
        let mut data = encode(&tree(), b"scan-root", 116_444_736_000_000_015, &|| false).unwrap();
        assert!(encode(&tree(), b"scan-root", 116_444_736_000_000_015, &|| true).is_none());
        assert!(decode(&data, b"different-root").is_none());
        assert!(decode(&data[..data.len() - 1], b"scan-root").is_none());
        let bad = data.len() - 10;
        data[bad] ^= 1;
        assert!(decode(&data, b"scan-root").is_none());
        data[0] ^= 1;
        assert!(decode(&data, b"scan-root").is_none());

        let mut t = tree();
        t.branches[2].nodes[0].name = r"..\outside".into();
        assert!(decode(
            &encode(&t, b"scan-root", 116_444_736_000_000_015, &|| false).unwrap(),
            b"scan-root"
        )
        .is_none());
        t.branches[2].nodes[0].name = "inside".into();
        t.branches[1].nodes[0].size -= 1;
        assert!(decode(
            &encode(&t, b"scan-root", 116_444_736_000_000_015, &|| false).unwrap(),
            b"scan-root"
        )
        .is_none());
    }
}
