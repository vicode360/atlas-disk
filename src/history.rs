//! Opt-in local metadata snapshots. Never used by map actions or removal.
use crate::{
    cache::Cache,
    scan::{identity::Anchor, Shared, ROOT},
    search,
    ui::{size, tr},
};
use eframe::egui::{self, Context};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{mpsc, Arc},
};

const MAGIC: &[u8] = b"ATL-HISTORY-1\n";
pub const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_ROWS: usize = 120_000;
const MAX_PATH: usize = 32_768;
const MAX_BINDING: usize = 131_072;
const PER_ROOT: usize = 6;
const TOTAL: usize = 24;
const DAY: i64 = 864_000_000_000;

#[derive(PartialEq, Eq, Debug)]
struct Folder {
    path: String,
    id: u64,
    bytes: u64,
    known: bool,
}
#[derive(PartialEq, Eq, Debug)]
struct Snapshot {
    root: Vec<u8>,
    display: String,
    saved: i64,
    volume_used: u64,
    folders: Vec<Folder>,
}
impl Snapshot {
    fn capture(table: &Shared, anchor: &Anchor, volume_used: u64) -> Option<Self> {
        if Anchor::capture(&anchor.base).as_ref() != Some(anchor) {
            return None;
        }
        let (mut folders, mut pending) = (Vec::<Folder>::new(), vec![(ROOT, String::new(), None)]);
        {
            let tree = table.read().ok()?;
            if !tree.complete || tree.anchor.as_ref() != Some(anchor) {
                return None;
            }
            let mut parents: Vec<Option<usize>> = Vec::new();
            let mut serialized_budget = 21usize; // Root row.
            while let Some((dir, path, parent)) = pending.pop() {
                if folders.len() >= MAX_ROWS || path.len() > MAX_PATH {
                    return None;
                }
                let branch = tree.branches.get(dir)?;
                let id = if let Some((p, n)) = branch.parent {
                    tree.branches.get(p)?.nodes.get(n)?.identity
                } else {
                    #[cfg(windows)]
                    {
                        anchor.chain.last()?.id
                    }
                    #[cfg(target_os = "macos")]
                    {
                        anchor.inode
                    }
                };
                if id == 0 {
                    return None;
                }
                let next = folders.len();
                let mut bytes = 0u64;
                let mut known = branch.fully_enumerated;
                for n in &branch.nodes {
                    if n.dir == 0 {
                        if n.identity == 0 {
                            known = false;
                        }
                        // The finalized scan already verified repeated aliases and
                        // chose one stable owner to which it attributes allocation.
                        bytes = bytes.checked_add(n.size)?;
                    } else {
                        if folders.len().checked_add(pending.len())?.checked_add(2)? > MAX_ROWS {
                            return None;
                        }
                        let len = path
                            .len()
                            .checked_add(usize::from(!path.is_empty()))?
                            .checked_add(n.name.len())?;
                        serialized_budget = serialized_budget.checked_add(21)?.checked_add(len)?;
                        // Leave room for the root binding and envelope as well.
                        if len > MAX_PATH
                            || serialized_budget > MAX_BYTES - MAX_BINDING - MAX_PATH - 64
                        {
                            return None;
                        }
                        let name = if path.is_empty() {
                            n.name.to_string()
                        } else {
                            format!("{path}/{}", n.name)
                        };
                        if !valid_path(&name) {
                            return None;
                        }
                        pending.push((n.dir, name, Some(next)));
                    }
                }
                folders.push(Folder {
                    path,
                    id,
                    bytes,
                    known,
                });
                parents.push(parent);
            }
            for i in (1..folders.len()).rev() {
                let parent = parents[i]?;
                folders[parent].known &= folders[i].known;
                folders[parent].bytes = folders[parent].bytes.checked_add(folders[i].bytes)?;
            }
        }
        if Anchor::capture(&anchor.base).as_ref() != Some(anchor) {
            return None;
        }
        Some(Self {
            root: anchor.cache_binding()?,
            display: anchor.base.display().to_string(),
            saved: search::reference_time(),
            volume_used,
            folders,
        })
    }
}
fn valid_path(s: &str) -> bool {
    s.is_empty()
        || s.split('/')
            .all(|p| !p.is_empty() && p != "." && p != ".." && !p.contains(['\\', ':', '\0']))
}
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |a, b| {
        (a ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}
fn field(out: &mut Vec<u8>, bytes: &[u8], max: usize) -> Option<()> {
    if bytes.len() > max || out.len().checked_add(bytes.len() + 4)? > MAX_BYTES {
        return None;
    }
    out.extend_from_slice(&u32::try_from(bytes.len()).ok()?.to_le_bytes());
    out.extend_from_slice(bytes);
    Some(())
}
fn encode(snapshots: &[Snapshot]) -> Option<Vec<u8>> {
    if snapshots.len() > TOTAL {
        return None;
    }
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&(snapshots.len() as u32).to_le_bytes());
    for s in snapshots {
        field(&mut out, &s.root, MAX_BINDING)?;
        field(&mut out, s.display.as_bytes(), MAX_PATH)?;
        out.extend_from_slice(&s.saved.to_le_bytes());
        out.extend_from_slice(&s.volume_used.to_le_bytes());
        if s.folders.is_empty() || s.folders.len() > MAX_ROWS {
            return None;
        }
        out.extend_from_slice(&(s.folders.len() as u32).to_le_bytes());
        for f in &s.folders {
            field(&mut out, f.path.as_bytes(), MAX_PATH)?;
            out.extend_from_slice(&f.id.to_le_bytes());
            out.extend_from_slice(&f.bytes.to_le_bytes());
            out.push(u8::from(f.known));
        }
    }
    if out.len() > MAX_BYTES - 8 {
        return None;
    }
    out.extend_from_slice(&hash(&out).to_le_bytes());
    Some(out)
}
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn part(&mut self, n: usize) -> Option<&'a [u8]> {
        let (first, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(first)
    }
    fn num(&mut self) -> Option<usize> {
        Some(u32::from_le_bytes(self.part(4)?.try_into().ok()?) as usize)
    }
    fn word(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.part(8)?.try_into().ok()?))
    }
    fn blob(&mut self, max: usize) -> Option<&'a [u8]> {
        let n = self.num()?;
        if n > max {
            return None;
        }
        self.part(n)
    }
    fn utf8(&mut self, max: usize) -> Option<String> {
        Some(std::str::from_utf8(self.blob(max)?).ok()?.to_owned())
    }
}
fn decode(bytes: &[u8]) -> Option<Vec<Snapshot>> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let (payload, check) = bytes.split_at_checked(bytes.len().checked_sub(8)?)?;
    if hash(payload) != u64::from_le_bytes(check.try_into().ok()?) {
        return None;
    }
    let mut r = Reader(payload.strip_prefix(MAGIC)?);
    let count = r.num()?;
    if count > TOTAL {
        return None;
    }
    let mut result = Vec::with_capacity(count);
    for _ in 0..count {
        let root = r.blob(MAX_BINDING)?.to_vec();
        let display = r.utf8(MAX_PATH)?;
        let saved = i64::try_from(r.word()?).ok()?;
        let volume_used = r.word()?;
        let n = r.num()?;
        if root.is_empty()
            || display.contains('\0')
            || !(1..=MAX_ROWS).contains(&n)
            || n > r.0.len() / 21
            || saved <= 116_444_736_000_000_000
            || saved > search::reference_time().saturating_add(DAY)
        {
            return None;
        }
        let mut folders = Vec::with_capacity(n);
        let (mut paths, mut ids) = (HashSet::new(), HashSet::new());
        for i in 0..n {
            let path = r.utf8(MAX_PATH)?;
            let id = r.word()?;
            let bytes = r.word()?;
            let known = match r.part(1)?[0] {
                0 => false,
                1 => true,
                _ => return None,
            };
            if path.is_empty() != (i == 0)
                || !valid_path(&path)
                || id == 0
                || !ids.insert(id)
                || !paths.insert(path.clone())
            {
                return None;
            }
            folders.push(Folder {
                path,
                id,
                bytes,
                known,
            });
        }
        if folders
            .iter()
            .skip(1)
            .any(|f| !paths.contains(parent(&f.path)))
        {
            return None;
        }
        result.push(Snapshot {
            root,
            display,
            saved,
            volume_used,
            folders,
        });
    }
    r.0.is_empty().then_some(result)
}
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

#[derive(Debug, PartialEq, Eq)]
struct Change {
    old: Option<String>,
    new: Option<String>,
    delta: Option<i128>,
}
fn compare(old: &Snapshot, new: &Snapshot) -> Vec<Change> {
    if old.root != new.root {
        return Vec::new();
    }
    let prior: BTreeMap<_, _> = old.folders.iter().map(|f| (f.id, f)).collect();
    let fresh: BTreeMap<_, _> = new.folders.iter().map(|f| (f.id, f)).collect();
    let prior_paths: BTreeMap<_, _> = old.folders.iter().map(|f| (f.path.as_str(), f)).collect();
    let fresh_paths: BTreeMap<_, _> = new.folders.iter().map(|f| (f.path.as_str(), f)).collect();
    let candidate = |f: &Folder, paths: &BTreeMap<&str, &Folder>| {
        let mut p = parent(&f.path);
        loop {
            if let Some(ancestor) = paths.get(p) {
                return ancestor.known;
            }
            if p.is_empty() {
                return false;
            }
            p = parent(p);
        }
    };
    let mut changes = Vec::new();
    for (id, a) in &prior {
        if let Some(b) = fresh.get(id) {
            let delta = (a.known && b.known).then_some(i128::from(b.bytes) - i128::from(a.bytes));
            if delta != Some(0) || a.path != b.path {
                changes.push(Change {
                    old: Some(a.path.clone()),
                    new: Some(b.path.clone()),
                    delta,
                });
            }
        } else {
            let delta = (a.known && candidate(a, &fresh_paths)).then_some(-i128::from(a.bytes));
            changes.push(Change {
                old: Some(a.path.clone()),
                new: None,
                delta,
            });
        }
    }
    for (id, b) in &fresh {
        if !prior.contains_key(id) {
            let delta = (b.known && candidate(b, &prior_paths)).then_some(i128::from(b.bytes));
            changes.push(Change {
                old: None,
                new: Some(b.path.clone()),
                delta,
            });
        }
    }
    changes.sort_unstable_by(|a, b| {
        a.new
            .as_ref()
            .or(a.old.as_ref())
            .cmp(&b.new.as_ref().or(b.old.as_ref()))
    });
    changes
}
fn retain(snapshots: &mut Vec<Snapshot>) {
    snapshots.sort_by_key(|s| std::cmp::Reverse(s.saved));
    let mut by_root = BTreeMap::<Vec<u8>, usize>::new();
    let now = search::reference_time();
    snapshots.retain(|s| {
        let n = by_root.entry(s.root.clone()).or_default();
        *n += 1;
        *n <= PER_ROOT && s.saved >= now.saturating_sub(30 * DAY)
    });
    snapshots.truncate(TOTAL);
}
fn load(cache: &Cache) -> Option<Vec<Snapshot>> {
    let raw = cache.read_history().ok()?;
    if raw.is_empty() {
        return Some(Vec::new());
    }
    let mut snapshots = decode(&raw)?;
    retain(&mut snapshots);
    Some(snapshots)
}
fn save(cache: &Cache, ticket: u64, snapshot: Snapshot) -> bool {
    let Some(mut all) = load(cache) else {
        return false;
    };
    all.push(snapshot);
    retain(&mut all);
    while !all.is_empty() {
        if let Some(raw) = encode(&all) {
            return cache.write_history(ticket, &raw).is_ok();
        }
        if all.len() == 1 {
            return false;
        }
        all.pop();
    }
    false
}

fn describe(snapshot: &Snapshot) -> String {
    let basis = &snapshot.folders[0];
    let date = search::reference_label(snapshot.saved);
    let amount = size(basis.bytes);
    let measured = if snapshot.volume_used == 0 {
        String::new()
    } else {
        format!(
            " · {}: {:.1}%",
            tr("volume coverage", "cobertura do volume"),
            100. * basis.bytes as f64 / snapshot.volume_used as f64
        )
    };
    format!(
        "{date} · {amount}{measured} · {}",
        if basis.known {
            tr("scan complete", "leitura completa")
        } else {
            tr("partial coverage", "cobertura parcial")
        }
    )
}

fn discard_snapshot(cache: &Cache, root: &[u8], saved: i64) -> bool {
    let Some(ticket) = cache.history_ticket() else {
        return false;
    };
    let Some(mut records) = load(cache) else {
        return false;
    };
    records.retain(|s| !(s.saved == saved && s.root == root));
    encode(&records).is_some_and(|data| cache.write_history(ticket, &data).is_ok())
}

#[derive(Default)]
pub struct History {
    pub open: bool,
    root: Vec<u8>,
    snapshots: Vec<Snapshot>,
    chosen: [usize; 2],
    shown: [usize; 2],
    items: Vec<Change>,
    status: &'static str,
    task: Option<mpsc::Receiver<bool>>,
}
impl History {
    fn reload(&mut self, cache: &Cache) {
        self.snapshots = load(cache).unwrap_or_default();
        self.items.clear();
        self.chosen = [1, 0];
        self.shown = [usize::MAX; 2];
    }
    pub fn show(
        &mut self,
        ctx: &Context,
        cache: &Cache,
        source: Option<(&Arc<Shared>, &Anchor, u64)>,
    ) {
        if let Some(task) = &self.task {
            match task.try_recv() {
                Ok(done) => {
                    self.task = None;
                    self.status = if done {
                        tr("Snapshot saved", "Retrato salvo")
                    } else {
                        tr(
                            "Snapshot could not be saved",
                            "Não foi possível salvar o retrato",
                        )
                    };
                    self.reload(cache);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.task = None;
                    self.status = tr("Snapshot interrupted", "Retrato interrompido");
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if !self.open {
            return;
        }
        let binding = source
            .and_then(|(_, a, _)| a.cache_binding())
            .unwrap_or_default();
        if binding != self.root {
            self.root = binding;
            self.reload(cache);
        }
        let mut open = self.open;
        egui::Window::new(tr("Storage history", "Histórico de uso"))
            .id(egui::Id::new("atlas_history")).open(&mut open).default_width(620.).show(ctx, |ui| {
                let mut enabled = cache.history_ticket().is_some();
                if ui.checkbox(&mut enabled,tr("Keep local history", "Guardar histórico local")).changed() {
                    self.status = if cache.set_history(enabled).is_ok() {
                        if enabled { tr("History enabled", "Histórico ativado") } else { tr("History removed", "Histórico apagado") }
                    } else { tr("Local history store is unavailable", "O armazenamento local do histórico está indisponível") };
                    self.reload(cache);
                }
                ui.label(tr("Optional, plaintext folder metadata only. Up to six snapshots per location, 24 in total, retained up to 30 days on history writes. No file contents or restore.", "Opcional, guarda só metadados de pastas, sem criptografia. Até seis retratos por origem, 24 no total, mantidos até 30 dias nas gravações do histórico. Não guarda nem restaura arquivos."));
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(enabled && self.task.is_none() && source.is_some(), egui::Button::new(tr("Save current scan", "Salvar análise atual"))).clicked() {
                        if let Some(((table,anchor,used),ticket)) = source.zip(cache.history_ticket()) {
                            let (tx,rx)=mpsc::channel();
                            let (table,anchor,cache,ctx)=(table.clone(),anchor.clone(),cache.clone(),ctx.clone());
                            self.task=Some(rx);
                            self.status=tr("Preparing snapshot...", "Preparando retrato...");
                            std::thread::spawn(move || {
                                let done = Snapshot::capture(&table,&anchor,used).is_some_and(|snap| save(&cache,ticket,snap));
                                let _=tx.send(done);
                                ctx.request_repaint();
                            });
                        }
                    }
                    if ui.button(tr("Clear all history", "Apagar todo o histórico")).clicked() {
                        self.status = if cache.clear_history().is_ok() { tr("History removed", "Histórico apagado") }
                            else { tr("Could not clear history", "Não foi possível apagar o histórico") };
                        self.reload(cache);
                    }
                });
                if !self.status.is_empty() { ui.label(self.status); }
                if self.root.is_empty() {
                    ui.label(tr("Open a current local scan to choose a location.", "Abra uma análise local atual para escolher a origem."));
                    return;
                }
                let rows: Vec<_> = self.snapshots.iter().filter(|s| s.root == self.root).collect();
                let mut remove=None;
                for row in &rows {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(describe(row));
                        if ui.add_enabled(self.task.is_none(),egui::Button::new(tr("Forget snapshot","Apagar retrato"))).clicked() {
                            remove=Some(row.saved);
                        }
                    });
                }
                if let Some(saved)=remove {
                    self.status=if discard_snapshot(cache,&self.root,saved) {
                        tr("Snapshot removed","Retrato apagado")
                    } else {
                        tr("Could not remove the snapshot","Não foi possível apagar o retrato")
                    };
                    self.reload(cache);
                    return;
                }
                if rows.len() < 2 {
                    ui.label(tr("Save two snapshots of this location to compare them.", "Salve dois retratos desta origem para compará-los."));
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    for (i,title) in [tr("Before", "Antes"),tr("After", "Depois")].into_iter().enumerate() {
                        egui::ComboBox::from_id_salt(("atlas_history_snapshot",i)).selected_text(
                            format!("{title}: {}",search::reference_label(rows[self.chosen[i]].saved))
                        ).show_ui(ui, |ui| {
                            for (index,row) in rows.iter().enumerate() {
                                ui.selectable_value(&mut self.chosen[i], index, search::reference_label(row.saved));
                            }
                        });
                    }
                });
                if self.chosen != self.shown {
                    self.items = compare(rows[self.chosen[0]],rows[self.chosen[1]]);
                    self.shown = self.chosen;
                }
                ui.label(tr("Allocated bytes by folder (descendants included); unknown means scan coverage was incomplete. Hard links are counted once.", "Bytes alocados por pasta (inclui descendentes); desconhecido indica cobertura incompleta. Links físicos contam uma só vez."));
                if self.items.is_empty() { ui.label(tr("No changes", "Sem mudanças")); }
                egui::ScrollArea::vertical().max_height(350.).show_rows(ui,36.,self.items.len(),|ui,range| {
                    for row in &self.items[range] {
                        let label = |p: &str| if p.is_empty() { rows[self.chosen[1]].display.clone() } else { p.replace('/',std::path::MAIN_SEPARATOR_STR) };
                        let name = match (&row.old,&row.new) {
                            (Some(a),Some(b)) if a != b => format!("{} → {}",label(a),label(b)),
                            (Some(a),_) | (_,Some(a)) => label(a),
                            _ => String::new(),
                        };
                        let change = row.delta.map_or_else(|| tr("Unknown", "Desconhecido").to_owned(),
                            |n| format!("{}{} ({} B)",if n < 0 {"−"} else if n > 0 {"+"} else {""},
                                size(n.unsigned_abs() as u64),n.unsigned_abs()));
                        ui.add_sized([ui.available_width(),34.],egui::Label::new(format!("{change}  {name}")).truncate()).on_hover_text(name);
                    }
                });
            });
        self.open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder(id: u64, path: &str, bytes: u64, known: bool) -> Folder {
        Folder {
            path: path.into(),
            id,
            bytes,
            known,
        }
    }
    fn snap(folders: Vec<Folder>) -> Snapshot {
        Snapshot {
            root: vec![1, 2],
            display: "Fixture".into(),
            saved: search::reference_time(),
            volume_used: 5_000_000_000,
            folders,
        }
    }
    #[test]
    fn native_history_matches_map_allocation_for_a_repeated_ntfs_identity() {
        use crate::scan::{scan, Stats};
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let base = std::env::current_dir().unwrap();
        let name = format!(
            "atlas-check-history-map-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = base.join(&name);
        fs::create_dir(&root).unwrap();
        for dir in ["A", "Z"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        fs::write(root.join("Z/copy.bin"), [13u8; 8192]).unwrap();
        fs::hard_link(root.join("Z/copy.bin"), root.join("A/first.bin")).unwrap();
        let table = Shared::default();
        scan(&root, &Stats::default(), 2, &table);
        let (anchor, expected, mapped) = {
            let t = table.read().unwrap();
            let mapped = t.branches[ROOT]
                .nodes
                .iter()
                .map(|n| (n.name.to_string(), n.size))
                .collect::<BTreeMap<_, _>>();
            (t.anchor.clone().unwrap(), t.size, mapped)
        };
        let snap = Snapshot::capture(&table, &anchor, 0).unwrap();
        assert_eq!(snap.folders[0].bytes, expected);
        for row in snap.folders.iter().skip(1) {
            assert_eq!(row.bytes, mapped[&row.path]);
        }
        assert!(snap.folders[0].known);
        let checked = fs::canonicalize(&root).unwrap();
        assert_eq!(
            checked.parent(),
            Some(fs::canonicalize(&base).unwrap().as_path())
        );
        assert_eq!(checked.file_name().unwrap(), name.as_str());
        for relative in ["Z/copy.bin", "A/first.bin"] {
            fs::remove_file(root.join(relative)).unwrap();
        }
        for dir in ["Z", "A"] {
            fs::remove_dir(root.join(dir)).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn exact_delta_rename_and_unknown_are_not_conflated() {
        let old = snap(vec![
            folder(1, "", 3_500_000_000, true),
            folder(2, "A", 2_000_000_000, true),
            folder(3, "B", 1_000_000_000, true),
            folder(4, "Name", 500_000_000, true),
        ]);
        let new = snap(vec![
            folder(1, "", 5_000_000_000, true),
            folder(2, "A", 4_000_000_000, true),
            folder(3, "B", 500_000_000, true),
            folder(4, "Renamed", 500_000_000, true),
        ]);
        let result = compare(&old, &new);
        assert_eq!(result[0].delta, Some(1_500_000_000));
        assert_eq!(result[1].delta, Some(2_000_000_000));
        assert_eq!(result[2].delta, Some(-500_000_000));
        assert_eq!(
            result[3],
            Change {
                old: Some("Name".into()),
                new: Some("Renamed".into()),
                delta: Some(0)
            }
        );
        let unknown = snap(vec![
            folder(1, "", 4_000_000_000, false),
            folder(2, "A", 4_000_000_000, true),
        ]);
        assert!(compare(&new, &unknown)
            .iter()
            .any(|d| d.old.as_deref() == Some("B") && d.delta.is_none()));
        let mut bytes = encode(&[old]).unwrap();
        assert_eq!(decode(&bytes).unwrap()[0].folders.len(), 4);
        bytes[0] ^= 1;
        assert!(decode(&bytes).is_none());
    }
    #[test]
    fn retention_is_per_root_and_bounded() {
        let mut x = (0..10)
            .map(|_| snap(vec![folder(1, "", 0, true)]))
            .collect::<Vec<_>>();
        x.push(snap(vec![folder(2, "", 0, false)]));
        x.last_mut().unwrap().root = vec![4];
        retain(&mut x);
        assert_eq!(x.len(), PER_ROOT + 1);
    }
}
