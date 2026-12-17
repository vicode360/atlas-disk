#[allow(dead_code)]
#[path = "../scan.rs"]
mod scan;
fn main() {
    let args: Vec<_> = std::env::args().collect();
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
