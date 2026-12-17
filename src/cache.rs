//! Optional one-snapshot cache for the last completed local NTFS scan.
//! A decoded cache is a painting input only: it never reaches live selection,
//! global search, Explorer actions, or removal verification.
use crate::{
    map::Map,
    scan::{identity::Anchor, Branch, Node, Tree, ROOT},
    ui::settings_path,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const MAGIC: &[u8] = b"ATL-CACHE-1\n";
const MAX_BYTES: usize = 72 * 1024 * 1024;
const MAX_NODES: usize = 1_000_000;
const MAX_BRANCHES: usize = 1_000_002;
const MAX_NAME: usize = 1024;
const MAX_BINDING: usize = 131_072;

#[derive(Default)]
struct State {
    enabled: bool,
    generation: u64,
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
        let root = settings_path().and_then(|p| p.parent().map(Path::to_path_buf));
        let enabled = root.as_ref().is_some_and(|p| {
            fs::read(p.join("scan-cache-enabled.txt")).is_ok_and(|v| v == b"on\n")
        });
        Self {
            root,
            state: Arc::new(Mutex::new(State {
                enabled,
                generation: 0,
            })),
        }
    }

    pub fn ticket(&self) -> Option<u64> {
        let s = self.state.lock().ok()?;
        (s.enabled && self.root.is_some()).then_some(s.generation)
    }

    pub fn set_enabled(&self, enabled: bool) -> io::Result<()> {
        let root = self.root.as_ref().ok_or(io::ErrorKind::NotFound)?;
        let mut s = self.state.lock().map_err(|_| io::ErrorKind::Other)?;
        fs::create_dir_all(root)?;
        fs::write(
            root.join("scan-cache-enabled.txt"),
            if enabled {
                b"on\n".as_slice()
            } else {
                b"off\n".as_slice()
            },
        )?;
        s.enabled = enabled;
        s.generation = s.generation.wrapping_add(1);
        Ok(())
    }

    pub fn clear(&self) -> io::Result<()> {
        let root = self.root.as_ref().ok_or(io::ErrorKind::NotFound)?;
        let mut s = self.state.lock().map_err(|_| io::ErrorKind::Other)?;
        s.generation = s.generation.wrapping_add(1);
        match fs::remove_file(root.join("scan-cache-v1.bin")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    pub fn load(&self, ticket: u64, root: &Path, previous: Option<&Anchor>) -> Option<Preview> {
        if self.ticket()? != ticket {
            return None;
        }
        let anchor = Anchor::capture(root)?;
        if previous.is_some_and(|p| p != &anchor) {
            return None;
        }
        let binding = anchor.cache_binding()?;
        let path = self.root.as_ref()?.join("scan-cache-v1.bin");
        let file = File::open(path).ok()?;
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
        let root = self.root.as_ref()?;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        let temporary = root.join(format!("scan-cache-{}-{nonce}.tmp", std::process::id()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)
            .ok()?;
        let guard = Pending(temporary);
        file.write_all(&bytes).ok()?;
        file.sync_all().ok()?;
        drop(file);
        let s = self.state.lock().ok()?;
        if !s.enabled || s.generation != ticket || cancelled() {
            return None;
        }
        fs::rename(&guard.0, root.join("scan-cache-v1.bin")).ok()?;
        Some(())
    }
}

struct Pending(PathBuf);
impl Drop for Pending {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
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
        let cache = Cache {
            root: Some(settings.clone()),
            state: Arc::default(),
        };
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
        cache.clear().unwrap();
        assert!(cache.load(ticket, &source, None).is_none());
        assert!(cache.save(ticket, &t, || false).is_none());
        cache.set_enabled(false).unwrap();
        assert!(cache.ticket().is_none());
        let canonical = fs::canonicalize(&fixture).unwrap();
        assert_eq!(
            canonical.parent(),
            Some(fs::canonicalize(working).unwrap().as_path())
        );
        assert_eq!(canonical.file_name().unwrap(), name.as_str());
        fs::remove_file(settings.join("scan-cache-enabled.txt")).unwrap();
        fs::remove_dir(settings).unwrap();
        fs::remove_dir(source).unwrap();
        fs::remove_dir(fixture).unwrap();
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
