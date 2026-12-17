use super::*;
use crate::scan::{identity::attributes, scan, Stats};
use std::time::{SystemTime, UNIX_EPOCH};

/// Every fixture is a fresh, non-shared directory in the test checkout.
/// The normal suite never asks Windows to erase or recycle any target.
struct Fixture {
    dir: PathBuf,
    id: Key,
}

impl Fixture {
    fn new() -> Self {
        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::current_dir().unwrap().join(format!(
            "atlas-check-{}-{nonce}-{}",
            std::process::id(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let id = Key::read(&attributes(&dir).unwrap()).unwrap();
        fs::create_dir(dir.join("data")).unwrap();
        fs::write(dir.join("outside.txt"), b"outside").unwrap();
        Self { dir, id }
    }
    fn base(&self) -> PathBuf {
        self.dir.join("data")
    }
    fn item(&self) -> PathBuf {
        self.base().join("ação.txt")
    }
    fn select(&self) -> Target {
        let tree = Arc::new(Shared::default());
        scan(&self.base(), &Stats::default(), 2, &tree);
        let read = tree.read().unwrap();
        assert!(read.anchor.is_some() && read.complete);
        let nodes = &read.branches[ROOT].nodes;
        assert_eq!(nodes.len(), 1);
        Target::from_entry(&self.base(), &nodes[0], &tree)
    }
    fn file(&self) -> Target {
        fs::write(self.item(), b"original").unwrap();
        self.select()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let root = fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
        let resolved = fs::canonicalize(&self.dir).unwrap();
        assert_eq!(resolved.parent(), Some(root.as_path()));
        assert!(resolved
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("atlas-check-"));
        assert_eq!(Key::read(&attributes(&self.dir).unwrap()).unwrap(), self.id);
        assert_eq!(fs::read(self.dir.join("outside.txt")).unwrap(), b"outside");
        fs::remove_dir_all(&self.dir).unwrap();
    }
}

fn must_block(target: &Target) {
    let result = target.execute(|_, _| panic!("a changed or unsupported item reached disposal"));
    assert!(result.is_err());
}

#[test]
fn roots_and_ambiguous_names_are_blocked_without_a_folder_blacklist() {
    for path in [
        r"C:\",
        r"\\server\share\data",
        r"\\?\C:\data",
        r"C:\x\CON.txt",
        r"C:\x\NUL",
        r"C:\..\a",
        r"C:\a\b. ",
        r"C:\x\file:stream",
        r"C:\x\.\f",
    ] {
        assert!(validate_path(Path::new(path)).is_err(), "{path}");
    }
    for p in [
        r"C:\Users\Example\Downloads\sample.bin",
        r"C:\Program Files (x86)\Steam\steamapps\common\Test Game",
        r"P:\Program Files\Example",
        r"P:\$cache\item",
        r"P:\Windows.old\fixture",
    ] {
        assert!(validate_path(Path::new(p)).is_ok(), "{p}");
    }
}

#[test]
fn expected_file_reaches_exact_handle_without_mutating_it() {
    let f = Fixture::new();
    let target = f.file();
    let mut seen = 0;
    target
        .execute(|pin, anchor| {
            pin.verify(anchor)?;
            assert_eq!(pin.path, f.item());
            assert_eq!(pin.key.id, target.id);
            assert!(!pin.key.directory);
            seen += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, 1);
    assert_eq!(fs::read(f.item()).unwrap(), b"original");
}

#[test]
fn changed_file_at_confirmation_keeps_replacement_and_original() {
    let f = Fixture::new();
    let target = f.file();
    let original = f.dir.join("original.txt");
    fs::rename(f.item(), &original).unwrap();
    fs::write(f.item(), b"replacement").unwrap();
    must_block(&target);
    assert_eq!(fs::read(f.item()).unwrap(), b"replacement");
    assert_eq!(fs::read(original).unwrap(), b"original");
}

#[test]
fn different_volume_wrong_kind_or_incomplete_scan_cannot_commit() {
    let f = Fixture::new();
    let mut target = f.file();
    target.is_dir = true;
    must_block(&target);
    target.is_dir = false;
    target.tree.write().unwrap().complete = false;
    must_block(&target);
    {
        let mut tree = target.tree.write().unwrap();
        tree.complete = true;
        for key in &mut tree.anchor.as_mut().unwrap().chain {
            key.volume ^= 1;
        }
    }
    must_block(&target);
    target.tree.write().unwrap().anchor = None;
    must_block(&target);
}

#[test]
fn different_ancestor_even_with_matching_leaf_hard_link_is_blocked() {
    let f = Fixture::new();
    let target = f.file();
    let original = f.dir.join("old");
    fs::rename(f.base(), &original).unwrap();
    fs::create_dir(f.base()).unwrap();
    fs::hard_link(original.join("ação.txt"), f.item()).unwrap();
    assert_eq!(
        Key::read(&attributes(&f.item()).unwrap()).unwrap().id,
        target.id
    );
    must_block(&target);
}

#[test]
fn junction_instead_of_ancestor_is_blocked() {
    let f = Fixture::new();
    let target = f.file();
    let original = f.dir.join("original");
    fs::rename(f.base(), &original).unwrap();
    let status=std::process::Command::new("powershell.exe")
        .args(["-NoProfile","-NonInteractive","-Command",
           "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:ATLAS_NEW_LINK -Target $env:ATLAS_ORIGINAL | Out-Null"])
        .env("ATLAS_NEW_LINK",f.base()).env("ATLAS_ORIGINAL",&original)
        .status().unwrap();
    assert!(status.success());
    must_block(&target);
    assert_eq!(fs::read(original.join("ação.txt")).unwrap(), b"original");
    // Remove the synthetic junction entry itself, never traverse it.
    fs::remove_dir(f.base()).unwrap();
}

#[test]
fn changed_or_unverified_folder_is_not_partially_started() {
    let f = Fixture::new();
    let folder = f.base().join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("before.txt"), b"before").unwrap();
    let selected = f.select();
    fs::write(folder.join("new.txt"), b"new").unwrap();
    must_block(&selected);
    assert_eq!(fs::read(folder.join("before.txt")).unwrap(), b"before");
    let incomplete = f.select();
    let branch = incomplete.tree.read().unwrap().branches[ROOT].nodes[0].dir;
    incomplete.tree.write().unwrap().branches[branch].fully_enumerated = false;
    must_block(&incomplete);
}

#[test]
fn partial_result_counts_only_committed_children_and_stops() {
    let f = Fixture::new();
    let folder = f.base().join("folder");
    fs::create_dir(&folder).unwrap();
    for name in ["a", "b", "c"] {
        fs::write(folder.join(name), b"data").unwrap();
    }
    let selected = f.select();
    let mut visits = 0;
    let result = selected.execute(|pin, _| {
        visits += 1;
        assert!(!pin.key.directory);
        if visits == 2 {
            return Err("synthetic failure".into());
        }
        Ok(())
    });
    let err = result.unwrap_err();
    assert!(err.contains("1. synthetic failure"), "{err}");
    assert_eq!(visits, 2);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
}

#[test]
fn recycle_rejects_stale_item_before_entering_shell() {
    let f = Fixture::new();
    let t = f.file();
    fs::rename(f.item(), f.dir.join("before")).unwrap();
    fs::write(f.item(), b"replacement").unwrap();
    assert!(t.apply(Mode::Trash).is_err());
    assert_eq!(fs::read(f.item()).unwrap(), b"replacement");
}

#[test]
#[ignore = "Disposable Windows NTFS VM only. Moves synthetic items into the Recycle Bin"]
fn disposable_recycle_fixture() {
    let f = Fixture::new();
    let target = f.file();
    let file_id = target.id;
    target.apply(Mode::Trash).unwrap();
    assert!(target.tree.read().unwrap().branches[ROOT].nodes.is_empty());
    assert!(!f.item().try_exists().unwrap());
    let folder = f.base().join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("child.txt"), b"fixture").unwrap();
    let target = f.select();
    target.apply(Mode::Trash).unwrap();
    let t = target.tree.read().unwrap();
    assert_eq!((t.files, t.size, t.dirs), (0, 0, 1));
    assert!(!folder.try_exists().unwrap());
    drop(t);
    // Only the disposable VM exercises the real Recycle Bin. Lookup is by
    // the two identities captured before this test initiated recycling.
    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").unwrap(),
        "github-hosted"
    );
    let bin = f
        .dir
        .ancestors()
        .last()
        .unwrap()
        .join("$Recycle.Bin")
        .join(bin::current_sid().unwrap());
    let tree = Arc::new(Shared::default());
    scan(&bin, &Stats::default(), 2, &tree);
    let item = |id| {
        let t = tree.read().unwrap();
        let n = t.branches[ROOT]
            .nodes
            .iter()
            .find(|n| n.identity == id)
            .expect("recycled fixture by file ID");
        Target::from_entry(&bin, n, &tree)
    };
    let single = item(file_id);
    let recycled = item(target.id);
    let record = |v: &Target| {
        v.path
            .with_file_name(bin::record_name(&v.path, Mode::Erase).unwrap().unwrap())
    };
    let info = record(&recycled);
    assert!(info.is_file() && record(&single).is_file());
    assert!(recycled.apply(Mode::Trash).is_err());
    recycled.apply(Mode::Erase).unwrap();
    assert!(!recycled.path.exists() && !info.exists());
    assert!(record(&single).exists());
    assert_eq!(fs::read(&single.path).unwrap(), b"original");
    // Model a restore record lost before the scan. This is the test file's
    // own record; other Recycle Bin entries are never touched.
    let own_info = record(&single);
    let saved = f.dir.join("only-this-fixtures-metadata");
    fs::rename(own_info, saved).unwrap();
    let fresh = Arc::new(Shared::default());
    scan(&bin, &Stats::default(), 2, &fresh);
    let orphan = {
        let t = fresh.read().unwrap();
        let n = t.branches[ROOT]
            .nodes
            .iter()
            .find(|n| n.identity == file_id)
            .unwrap();
        Target::from_entry(&bin, n, &fresh)
    };
    assert!(orphan.path.exists());
    let again = f.base().join("second-folder");
    fs::create_dir(&again).unwrap();
    fs::write(again.join("part.txt"), b"second").unwrap();
    let second = f.select();
    second.apply(Mode::Trash).unwrap();
    let base = bin.parent().unwrap();
    let grouped = Arc::new(Shared::default());
    scan(base, &Stats::default(), 2, &grouped);
    let account = {
        let t = grouped.read().unwrap();
        let n = t.branches[ROOT]
            .nodes
            .iter()
            .find(|n| n.name.eq_ignore_ascii_case(&bin::current_sid().unwrap()))
            .unwrap();
        Target::from_entry(base, n, &grouped)
    };
    let entries = bin::targets(&account).unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().any(|x| x.id == file_id));
    let sub = entries.iter().find(|x| x.id == second.id).unwrap();
    let locked = File::open(sub.path.join("part.txt")).unwrap();
    assert!(account.apply(Mode::Erase).is_err());
    assert!(single.path.is_file() && sub.path.is_dir());
    drop(locked);
    account.apply(Mode::Erase).unwrap();
    assert!(bin.is_dir() && !sub.path.exists() && !single.path.exists());
    assert!(!record(sub).exists());
    eprintln!("verified account folder, preflight lock and preserved container");
    eprintln!("verified one paired folder, surviving sibling and one orphaned payload");
}

#[test]
#[ignore = "Run only on disposable NTFS VM: actually erases synthetic files and directories"]
fn disposable_windows_fixture() {
    let f = Fixture::new();
    let target = f.file();
    target.apply(Mode::Erase).unwrap();
    assert!(target.tree.read().unwrap().branches[ROOT].nodes.is_empty());
    assert!(!f.item().try_exists().unwrap());
    let folder = f.base().join("folder");
    fs::create_dir(&folder).unwrap();
    let game = folder.join(r"Program Files (x86)\Steam\steamapps\common\Synthetic Game\data");
    fs::create_dir_all(&game).unwrap();
    for i in 0..256 {
        fs::write(game.join(format!("part-{i}.pak")), [3; 1024]).unwrap();
    }
    let asset = game.join("asset.bin");
    fs::write(&asset, b"readonly").unwrap();
    let mut perms = fs::metadata(&asset).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&asset, perms).unwrap();
    let target = f.select();
    let in_use = File::open(game.join("part-170.pak")).unwrap();
    assert!(target.apply(Mode::Erase).unwrap_err().contains("in use"));
    assert_eq!(fs::read_dir(&game).unwrap().count(), 257);
    drop(in_use);
    target.apply(Mode::Erase).unwrap();
    assert_eq!(
        target
            .progress
            .deleted
            .load(std::sync::atomic::Ordering::Relaxed),
        257
    );
    eprintln!("verified locked game preflight and parallel removal including read-only content");
    let t = target.tree.read().unwrap();
    assert_eq!((t.files, t.size, t.dirs), (0, 0, 1));
    assert!(!folder.try_exists().unwrap());
}

#[test]
fn detach_preserves_other_branches_and_transfers_link_ownership() {
    let f = Fixture::new();
    let root = f.base();
    for name in ["a", "b", "c"] {
        fs::create_dir(root.join(name)).unwrap()
    }
    fs::write(root.join("a/original"), [42; 16384]).unwrap();
    fs::hard_link(root.join("a/original"), root.join("b/alias")).unwrap();
    fs::write(root.join("a/extra"), [1; 4096]).unwrap();
    fs::write(root.join("c/other"), [2; 8192]).unwrap();
    let data = Shared::default();
    scan(&root, &Stats::default(), 4, &data);
    let mut t = data.write().unwrap();
    let lookup = |t: &Tree, name: &str| {
        t.branches[ROOT]
            .nodes
            .iter()
            .find(|n| &*n.name == name)
            .unwrap()
            .clone()
    };
    let a = lookup(&t, "a");
    let b = lookup(&t, "b");
    let c = lookup(&t, "c");
    let keep = t.branches[c.dir].nodes.as_ptr();
    let alias = t.branches[b.dir].nodes[0].clone();
    assert!(a.size > 0 && alias.allocated > 0);
    let before = (t.files, t.size, t.dirs);
    assert!(t
        .detach(&root.join("a"), a.identity + 1, true, None)
        .is_none());
    assert_eq!((t.files, t.size, t.dirs), before);
    // No disk change here. A rescan would still see a, so the assertions
    // distinguish an in-memory edit from rebuilding any subtree.
    t.detach(&root.join("a"), a.identity, true, None).unwrap();
    assert_eq!(t.branches[c.dir].nodes.as_ptr(), keep);
    assert_eq!((t.files, t.dirs), (2, 3));
    assert_eq!(lookup(&t, "b").size, alias.allocated);
    assert_eq!(t.size, c.size + alias.allocated);
    assert!(t.branches[a.dir].nodes.is_empty());
    for (slot, n) in t.branches[ROOT].nodes.iter().enumerate() {
        assert_eq!(t.branches[n.dir].parent, Some((ROOT, slot)));
    }
    t.detach(&root.join("b/alias"), alias.identity, false, Some(100))
        .unwrap();
    assert_eq!(t.size, c.size);
    assert_eq!(lookup(&t, "b").files, 0);
    assert_eq!(lookup(&t, "b").modified, 100);
    assert!(t.complete);
}
#[test]
fn zero_byte_removal_does_not_change_occupied_space() {
    let f = Fixture::new();
    fs::write(f.item(), []).unwrap();
    let sel = f.select();
    let mut t = sel.tree.write().unwrap();
    t.detach(&sel.path, sel.id, false, None).unwrap();
    assert_eq!((t.files, t.size, t.dirs), (0, 0, 1));
    assert!(t.detach(&sel.path, sel.id, false, None).is_none());
}

#[test]
fn long_unicode_paths_and_empty_folders_survive_scan() {
    let f = Fixture::new();
    let mut dir = f.base();
    for _ in 0..8 {
        dir = dir.join("Pasta longa com espaço e acentuação");
        fs::create_dir(&dir).unwrap();
    }
    fs::create_dir(dir.join("空")).unwrap();
    fs::write(dir.join("ação-📁.txt"), [1; 4096]).unwrap();
    let data = Shared::default();
    let stats = Stats::default();
    scan(&f.base(), &stats, 2, &data);
    let tree = data.read().unwrap();
    assert_eq!(stats.errors.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!((tree.dirs, tree.files), (10, 1));
    let nodes = || tree.branches.iter().flat_map(|branch| &branch.nodes);
    assert!(nodes().any(|node| &*node.name == "ação-📁.txt" && node.logical == 4096));
    assert!(nodes().any(|node| &*node.name == "空" && node.dir != 0 && node.files == 0));
}

#[test]
fn bin_entries_are_scoped_to_the_current_account() {
    let base = Path::new(r"C:\$Recycle.Bin");
    let account = base.join(bin::current_sid().unwrap());
    for path in [
        base.to_owned(),
        account.clone(),
        account.join("desktop.ini"),
        account.join("$IABC123"),
        base.join(r"S-1-0-0\$R123456"),
    ] {
        assert!(bin::record_name(&path, Mode::Erase).is_err());
    }
    let payload = account.join("$RABC123");
    assert!(bin::record_name(&payload, Mode::Trash).is_err());
    assert_eq!(
        bin::record_name(&payload, Mode::Erase).unwrap().as_deref(),
        Some("$IABC123")
    );
    assert_eq!(
        bin::record_name(&payload.join("nested"), Mode::Erase).unwrap(),
        None
    );
}

#[test]
fn an_open_game_file_blocks_every_commit_then_retry_succeeds() {
    let f = Fixture::new();
    let folder = f
        .base()
        .join("steamapps")
        .join("common")
        .join("Synthetic Game");
    fs::create_dir_all(&folder).unwrap();
    for i in 0..80 {
        fs::write(folder.join(format!("map-{i}.pak")), [7; 2048]).unwrap();
    }
    fs::hard_link(folder.join("map-0.pak"), folder.join("alias")).unwrap();
    let selected = f.select();
    let file = File::open(folder.join("map-25.pak")).unwrap();
    let fail = selected
        .execute(|_, _| panic!("must not delete before preflight completes"))
        .unwrap_err();
    assert!(
        fail.contains("in use") && fail.contains("map-25.pak"),
        "{fail}"
    );
    assert!(selected
        .progress
        .can_retry
        .load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(selected.tree.read().unwrap().files, 81);
    drop(file);
    let mut visits = 0;
    selected
        .execute(|pin, anchor| {
            pin.verify(anchor)?;
            visits += 1;
            Ok(())
        })
        .unwrap();
    assert!(!selected
        .progress
        .can_retry
        .load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(visits, 84);
    assert_eq!(selected.tree.read().unwrap().files, 0);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 81);
}

#[test]
fn confirmed_partial_work_only_patches_finished_entries() {
    let f = Fixture::new();
    let root = f.base().join("game");
    for child in ["textures", "music"] {
        let folder = root.join(child);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("part"), [2; 4096]).unwrap();
    }
    let target = f.select();
    let mut dirs = 0;
    let result = target.execute(|pin, _| {
        if pin.key.directory {
            dirs += 1;
            if dirs == 2 {
                return Err("synthetic interruption".into());
            }
        }
        Ok(())
    });
    assert!(result.unwrap_err().contains("3. synthetic interruption"));
    assert!(!target
        .progress
        .can_retry
        .load(std::sync::atomic::Ordering::Relaxed));
    let t = target.tree.read().unwrap();
    assert_eq!((t.files, t.dirs, t.size), (0, 3, 0));
    assert_eq!(t.branches[t.branches[ROOT].nodes[0].dir].nodes.len(), 1);
    assert!(t.complete);
}

#[test]
fn root_and_account_folder_select_identical_payloads_only() {
    let f = Fixture::new();
    let sid = bin::current_sid().unwrap();
    let root = f.base().join("$Recycle.Bin");
    let account = root.join(&sid);
    fs::create_dir_all(account.join("$RABC123")).unwrap();
    fs::write(account.join("$RABC123/asset"), b"item").unwrap();
    for name in ["$RXYZ123", "$IABC123", "desktop.ini"] {
        fs::write(account.join(name), b"fixture").unwrap();
    }
    fs::create_dir(root.join("S-1-0-0")).unwrap();
    fs::write(root.join("S-1-0-0/$ROTHER1"), b"other").unwrap();
    let tree = Arc::new(Shared::default());
    scan(&f.base(), &Stats::default(), 2, &tree);
    // Test only the in-memory selection plan. No operation on the mapped path.
    let base = Path::new(r"Q:\");
    let (all, mine, other) = {
        let mut t = tree.write().unwrap();
        t.anchor.as_mut().unwrap().base = base.to_owned();
        let root = &t.branches[ROOT].nodes[0];
        let all = Target::from_entry(base, root, &tree);
        let select = |name: &str| {
            let n = t.branches[root.dir]
                .nodes
                .iter()
                .find(|n| n.name.as_ref() == name)
                .unwrap();
            Target::from_entry(&all.path, n, &tree)
        };
        let mine = select(&sid);
        let other = select("S-1-0-0");
        (all, mine, other)
    };
    for selected in [all, mine] {
        assert!(selected.bin_container());
        let items = bin::targets(&selected).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items
            .iter()
            .all(|x| x.path.starts_with(base.join("$Recycle.Bin").join(&sid))));
        assert!(items
            .iter()
            .any(|x| x.is_dir && x.path.ends_with("$RABC123")));
        assert!(items
            .iter()
            .any(|x| !x.is_dir && x.path.ends_with("$RXYZ123")));
    }
    assert!(bin::targets(&other).is_err());
}
