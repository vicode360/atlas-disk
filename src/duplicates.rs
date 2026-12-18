//! Read-only duplicate suggestions. Never turns a result into a removal target.
#[cfg(windows)]
use crate::scan::identity::Key;
use crate::{
    map::path_of,
    scan::{identity::Anchor, Shared},
    ui::{size, tr},
};
use eframe::egui::*;
#[cfg(any(test, windows))]
use std::fs::OpenOptions;
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    hash::Hasher,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::Duration,
};
#[cfg(windows)]
use windows_sys::Win32::Storage::FileSystem::*;

#[cfg(target_os = "macos")]
const CLOUD: u32 = crate::scan::DATALESS;
#[cfg(windows)]
const CLOUD: u32 = FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
const BUFFER: usize = 65536;

#[derive(Clone)]
struct Candidate {
    path: PathBuf,
    id: u64,
    bytes: u64,
    modified: i64,
}
impl Candidate {
    #[cfg(target_os = "macos")]
    fn open(&self, anchor: &Anchor) -> Option<File> {
        crate::scan::checked_file(anchor, &self.path, self.id, self.bytes, self.modified)
    }
    #[cfg(windows)]
    fn open(&self, anchor: &Anchor) -> Option<File> {
        let attrs = std::fs::symlink_metadata(&self.path).ok()?;
        if attrs.file_attributes() & CLOUD != 0 || !attrs.is_file() {
            return None;
        }
        let file = OpenOptions::new()
            .access_mode(FILE_READ_DATA | FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_SEQUENTIAL_SCAN,
            )
            .open(&self.path)
            .ok()?;
        let key = Key::read(&file).ok()?;
        let meta = file.metadata().ok()?;
        if key
            != (Key {
                volume: anchor.chain.first()?.volume,
                id: self.id,
                directory: false,
            })
            || meta.file_attributes() & CLOUD != 0
            || meta.len() != self.bytes
            || meta.last_write_time() != u64::try_from(self.modified).ok()?
            || !anchor.matches(&self.path, &file)
        {
            return None;
        }
        Some(file)
    }
}

fn same_bytes(
    a: &mut impl Read,
    b: &mut impl Read,
    mut remaining: u64,
    cancel: &AtomicBool,
) -> Option<bool> {
    let mut left = vec![0; BUFFER];
    let mut right = vec![0; BUFFER];
    while remaining > 0 {
        if cancel.load(Relaxed) {
            return None;
        }
        let n = remaining.min(BUFFER as u64) as usize;
        a.read_exact(&mut left[..n]).ok()?;
        b.read_exact(&mut right[..n]).ok()?;
        if left[..n] != right[..n] {
            return Some(false);
        }
        remaining -= n as u64;
    }
    (!cancel.load(Relaxed)).then_some(true)
}

fn fingerprint(c: &Candidate, anchor: &Anchor, cancel: &AtomicBool) -> Option<u64> {
    let mut file = c.open(anchor)?;
    let mut buf = vec![0; BUFFER];
    let mut left = c.bytes;
    // A transient fingerprint is only a grouping hint; byte equality below
    // is required, including if a deliberately colliding hash is observed.
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    while left > 0 {
        if cancel.load(Relaxed) {
            return None;
        }
        let n = left.min(BUFFER as u64) as usize;
        file.read_exact(&mut buf[..n]).ok()?;
        hash.write(&buf[..n]);
        left -= n as u64;
    }
    Some(hash.finish())
}

struct Group {
    logical_bytes: u64,
    paths: Vec<PathBuf>,
}
struct ResultSet {
    groups: Vec<Group>,
    skipped: usize,
}

fn group_equal(
    buckets: impl IntoIterator<Item = Vec<Candidate>>,
    anchor: &Anchor,
    cancel: &AtomicBool,
) -> Option<ResultSet> {
    let mut result = ResultSet {
        groups: Vec::new(),
        skipped: 0,
    };
    for bucket in buckets {
        if cancel.load(Relaxed) {
            return None;
        }
        let mut hashes: HashMap<u64, Vec<Candidate>> = HashMap::new();
        let mut seen = HashSet::new();
        for c in bucket {
            if cancel.load(Relaxed) {
                return None;
            }
            if seen.contains(&c.id) {
                continue;
            }
            let Some(hash) = fingerprint(&c, anchor, cancel) else {
                result.skipped += 1;
                continue;
            };
            seen.insert(c.id);
            hashes.entry(hash).or_default().push(c);
        }
        for candidates in hashes.into_values().filter(|x| x.len() > 1) {
            let mut equal: Vec<Vec<Candidate>> = Vec::new();
            for current in candidates {
                if cancel.load(Relaxed) {
                    return None;
                }
                let Some(mut readable) = current.open(anchor) else {
                    result.skipped += 1;
                    continue;
                };
                let mut matched = None;
                for (index, set) in equal.iter_mut().enumerate() {
                    // Open a member that is still current; later final
                    // verification rebuilds each group against one reference.
                    let Some(mut reference) = set.iter().find_map(|item| item.open(anchor)) else {
                        continue;
                    };
                    use std::io::{Seek, SeekFrom};
                    readable.seek(SeekFrom::Start(0)).ok()?;
                    if same_bytes(&mut reference, &mut readable, current.bytes, cancel)
                        == Some(true)
                    {
                        matched = Some(index);
                        break;
                    }
                }
                if let Some(index) = matched {
                    equal[index].push(current);
                } else {
                    equal.push(vec![current]);
                }
            }
            for candidates in equal.into_iter().filter(|x| x.len() > 1) {
                let mut valid = Vec::new();
                let mut iterator = candidates.into_iter();
                let Some((head, mut witness)) = iterator.find_map(|item| match item.open(anchor) {
                    Some(f) => Some((item, f)),
                    None => {
                        result.skipped += 1;
                        None
                    }
                }) else {
                    continue;
                };
                for c in iterator {
                    if cancel.load(Relaxed) {
                        return None;
                    }
                    let Some(mut file) = c.open(anchor) else {
                        result.skipped += 1;
                        continue;
                    };
                    use std::io::{Seek, SeekFrom};
                    witness.seek(SeekFrom::Start(0)).ok()?;
                    if same_bytes(&mut witness, &mut file, head.bytes, cancel) == Some(true) {
                        valid.push(c.path);
                    } else {
                        result.skipped += 1;
                    }
                }
                if !valid.is_empty() {
                    valid.push(head.path);
                    valid.sort();
                    result.groups.push(Group {
                        logical_bytes: head.bytes,
                        paths: valid,
                    });
                }
            }
        }
    }
    result.groups.sort_unstable_by(|a, b| {
        b.logical_bytes
            .cmp(&a.logical_bytes)
            .then(a.paths.cmp(&b.paths))
    });
    (!cancel.load(Relaxed)).then_some(result)
}

fn find(data: &Shared, root: &Path, cancel: &AtomicBool) -> Option<ResultSet> {
    let (anchor, candidates, preskipped) = {
        let t = data.read().ok()?;
        if !t.complete {
            return None;
        }
        let anchor = t.anchor.clone()?;
        if Anchor::capture(root).as_ref() != Some(&anchor) {
            return None;
        }
        let mut sizes = BTreeMap::<u64, Vec<(usize, usize)>>::new();
        let mut skipped = 0;
        for (d, branch) in t.branches.iter().enumerate() {
            if cancel.load(Relaxed) {
                return None;
            }
            for (slot, n) in branch.nodes.iter().enumerate().filter(|(_, n)| n.dir == 0) {
                if n.identity == 0 || n.modified <= 0 || n.attributes & CLOUD != 0 {
                    skipped += 1;
                } else {
                    sizes.entry(n.logical).or_default().push((d, slot));
                }
            }
        }
        let mut candidates = Vec::new();
        for entries in sizes.into_values().filter(|xs| xs.len() > 1) {
            if cancel.load(Relaxed) {
                return None;
            }
            candidates.push(
                entries
                    .into_iter()
                    .map(|(dir, slot)| {
                        let n = &t.branches[dir].nodes[slot];
                        Candidate {
                            path: path_of(&t, root, dir).join(n.name.as_ref()),
                            id: n.identity,
                            bytes: n.logical,
                            modified: n.modified,
                        }
                    })
                    .collect::<Vec<_>>(),
            );
        }
        (anchor, candidates, skipped)
    };
    let mut hits = group_equal(candidates, &anchor, cancel)?;
    hits.skipped += preskipped;
    (Anchor::capture(root).as_ref() == Some(&anchor)).then_some(hits)
}

#[derive(Default)]
pub struct Duplicates {
    pub open: bool,
    running: Option<Worker>,
    result: Option<ResultSet>,
    selected: usize,
    failed: bool,
}
struct Worker {
    cancel: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Option<ResultSet>>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}
impl Duplicates {
    pub fn discard(&mut self) {
        self.running = None;
        self.result = None;
        self.failed = false;
        self.selected = 0;
    }

    fn start(&mut self, data: Arc<Shared>, source: PathBuf, ctx: &Context) {
        self.discard();
        let (send, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let signal = cancel.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(find(&data, &source, &signal));
            ctx.request_repaint();
        });
        self.running = Some(Worker { cancel, receiver });
    }

    pub fn show(&mut self, ctx: &Context, data: &Arc<Shared>, source: &Path, can_start: bool) {
        if !self.open {
            return;
        }
        if !can_start {
            self.discard();
        }
        if let Some(receiver) = self.running.as_ref().map(|w| &w.receiver) {
            match receiver.try_recv() {
                Ok(result) => {
                    self.running = None;
                    self.failed = result.is_none();
                    self.result = result;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.running = None;
                    self.failed = true;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(150));
                }
            }
        }
        let mut open = self.open;
        Window::new(tr("Duplicate review", "Revisão de duplicatas"))
            .id(Id::new("atlas_duplicates")).open(&mut open).default_width(540.)
            .show(ctx, |ui| {
                ui.label(tr("Matches by logical size, a transient hash and an exact byte comparison. No files are removed.",
                    "Compara por tamanho lógico, hash temporário e igualdade byte a byte. Não exclui arquivos."));
                if self.running.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr("Comparing local files…", "Comparando arquivos locais…"));
                        if ui.button(tr("Cancel", "Cancelar")).clicked() { self.discard(); }
                    });
                } else if ui.add_enabled(can_start, Button::new(tr("Find identical files", "Procurar arquivos idênticos"))).clicked() {
                    self.start(data.clone(), source.to_owned(), ctx);
                }
                if self.failed {
                    ui.label(tr("Could not verify the current scan. Refresh the original location and try again.",
                        "Não foi possível validar a análise atual. Atualize a origem e tente novamente."));
                }
                let Some(result) = &self.result else { return; };
                ui.label(format!("{}: {} · {}: {}",
                    tr("Confirmed groups", "Grupos confirmados"), result.groups.len(),
                    tr("Unavailable or changed", "Indisponíveis ou alterados"), result.skipped));
                if result.groups.is_empty() { return; }
                ui.add(Slider::new(&mut self.selected, 0..=result.groups.len()-1).text(tr("Group", "Grupo")));
                let group = &result.groups[self.selected];
                ui.label(format!("{} · {} {}", size(group.logical_bytes), group.paths.len(), tr("paths", "caminhos")));
                ScrollArea::vertical().id_salt(self.selected).max_height(240.).show_rows(ui, 24., group.paths.len(), |ui, range| {
                    for i in range {
                        ui.add(Label::new(group.paths[i].display().to_string()).truncate())
                            .on_hover_text(group.paths[i].display().to_string());
                    }
                });
                if ui.button(tr("Copy group paths", "Copiar caminhos do grupo")).clicked() {
                    ctx.copy_text(group.paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"));
                }
                ui.label(tr("Evidence is from the time of comparison. Cloud-only and changed files are skipped; hard links are not separate copies.",
                    "Resultado do momento da comparação. Arquivos só na nuvem ou alterados são ignorados; hard links não são cópias adicionais."));
            });
        self.open = open;
        if !open {
            self.discard();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_fixture_compares_distinct_current_contents_and_skips_changed_identity() {
        use crate::scan::{scan, Stats};
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let base = std::env::current_dir().unwrap();
        let name = format!(
            "atlas-check-duplicates-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = base.join(&name);
        fs::create_dir(&root).unwrap();
        for (n, b) in [
            ("a.bin", b"abcd"),
            ("b.bin", b"abcd"),
            ("different.bin", b"abce"),
            ("changed.bin", b"abcd"),
            ("replaced.bin", b"abcd"),
        ] {
            fs::write(root.join(n), b).unwrap();
        }
        fs::hard_link(root.join("a.bin"), root.join("also-a.bin")).unwrap();
        let original_time = fs::metadata(root.join("replaced.bin"))
            .unwrap()
            .modified()
            .unwrap();
        let table = Shared::default();
        scan(&root, &Stats::default(), 2, &table);
        fs::write(root.join("changed.bin"), b"changed length").unwrap();
        fs::rename(root.join("replaced.bin"), root.join("moved-away.bin")).unwrap();
        fs::write(root.join("replaced.bin"), b"abcd").unwrap();
        OpenOptions::new()
            .write(true)
            .open(root.join("replaced.bin"))
            .unwrap()
            .set_modified(original_time)
            .unwrap();
        let result = find(&table, &root, &AtomicBool::new(false)).unwrap();
        assert_eq!(result.groups.len(), 1);
        assert!(result.skipped >= 2);
        assert_eq!(result.groups[0].logical_bytes, 4);
        let names: Vec<_> = result.groups[0]
            .paths
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap())
            .collect();
        assert!(matches!(
            names.as_slice(),
            ["a.bin", "b.bin"] | ["also-a.bin", "b.bin"]
        ));
        let checked = fs::canonicalize(&root).unwrap();
        assert_eq!(
            checked.parent(),
            Some(fs::canonicalize(&base).unwrap().as_path())
        );
        assert_eq!(checked.file_name().unwrap(), name.as_str());
        for path in [
            "a.bin",
            "b.bin",
            "different.bin",
            "changed.bin",
            "replaced.bin",
            "moved-away.bin",
            "also-a.bin",
        ] {
            fs::remove_file(root.join(path)).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn same_size_is_not_proof_and_cancellation_interrupts() {
        let no = AtomicBool::new(false);
        assert_eq!(
            same_bytes(&mut &b"1234"[..], &mut &b"1235"[..], 4, &no),
            Some(false)
        );
        assert_eq!(
            same_bytes(&mut &b"1234"[..], &mut &b"1234"[..], 4, &no),
            Some(true)
        );
        assert!(same_bytes(&mut &b"12"[..], &mut &b"12"[..], 2, &AtomicBool::new(true)).is_none());
    }
}
