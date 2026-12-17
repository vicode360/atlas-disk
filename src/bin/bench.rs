#[path = "bench/ntfs.rs"]
mod ntfs;
#[allow(dead_code)]
#[path = "../scan.rs"]
mod scan;
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.len() == 3 && args[2] == "--ntfs" {
        if let Err(e) = ntfs::run(std::path::Path::new(&args[1])) {
            eprintln!("NTFS validation failed: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.len() < 3
        || args[2..]
            .iter()
            .any(|s| !matches!(s.parse::<usize>(), Ok(1..=128)))
    {
        eprintln!("usage: bench.exe <folder> <threads... | --ntfs>");
        std::process::exit(2);
    }
    for arg in &args[2..] {
        let s = scan::Stats::default();
        let tree = scan::Shared::default();
        let t = std::time::Instant::now();
        scan::scan(
            std::path::Path::new(&args[1]),
            &s,
            arg.parse().unwrap(),
            &tree,
        );
        if std::env::var_os("ATLAS_TIMING").is_some() {
            eprintln!(
                "first_bytes_us={}",
                s.first_bytes_us.load(std::sync::atomic::Ordering::Relaxed)
            );
        }
        let root = tree.read().unwrap();
        println!(
            "threads={arg} time={:.3}s files={} dirs={} errors={:?} skipped={:?} bytes={}",
            t.elapsed().as_secs_f64(),
            root.files,
            root.dirs,
            s.errors,
            s.skipped,
            root.size
        );
    }
}
