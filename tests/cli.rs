use file_minnow::{
    config::RawPath,
    query::SearchRequest,
    run_counts::RunCounts,
    service::{self, Request},
    store,
};
use std::{
    fs,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
fn cli_and_daemon_end_to_end() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("files");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("invoice.pdf"), b"invoice").unwrap();
    fs::write(root.join("notes.txt"), b"notes").unwrap();
    let cache = store::prepare(&t.path().join("cache")).unwrap();
    let bin = env!("CARGO_BIN_EXE_file-minnow");
    let output = Command::new(bin)
        .args(["--data-dir"])
        .arg(&cache)
        .args(["index", "--root"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(bin)
        .arg("--data-dir")
        .arg(&cache)
        .args(["search", "ext:pdf", "--null"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stdout.ends_with(b"invoice.pdf\0"));
    // Run counts are read from their file when no daemon is asked.
    let paths = Command::new(bin)
        .arg("--data-dir")
        .arg(&cache)
        .arg("paths")
        .output()
        .unwrap();
    let paths: serde_json::Value = serde_json::from_slice(&paths.stdout).unwrap();
    let settings = std::path::PathBuf::from(paths["settings"].as_str().unwrap());
    RunCounts::load(RunCounts::path_for(&settings))
        .record(&[RawPath::new(&root.join("notes.txt"))]);
    let output = Command::new(bin)
        .arg("--data-dir")
        .arg(&cache)
        .args(["search", "file:", "--sort", "run-count", "--descending"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let first = output.stdout.split(|b| *b == b'\n').next().unwrap();
    assert!(first.ends_with(b"notes.txt"));
    // Every match as an Everything file list, readable again.
    let output = Command::new(bin)
        .arg("--data-dir")
        .arg(&cache)
        .args(["search", "--efu", "--limit", "1"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let records = file_minnow::efu::read(&output.stdout, &root).unwrap();
    assert_eq!(
        records.len(),
        3,
        "the folder and both files, whatever --limit says"
    );
    assert!(
        records
            .iter()
            .any(|r| r.path.ends_with("/invoice.pdf") && r.size == 7)
    );
    assert!(
        records
            .iter()
            .any(|r| r.folder && r.path == root.display().to_string())
    );
    let _daemon = Daemon(
        Command::new(bin)
            .arg("--data-dir")
            .arg(&cache)
            .args(["daemon", "--root"])
            .arg(&root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let start = Instant::now();
    loop {
        if let Ok(r) = service::request(&cache, &Request::Status)
            && r.status.generation > 0
            && !r.status.scanning
        {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(30));
    }
    let response = service::request(
        &cache,
        &Request::Search(SearchRequest {
            query: "ext:pdf".into(),
            ..Default::default()
        }),
    )
    .unwrap();
    assert!(response.error.is_none());
    assert_eq!(response.search.unwrap().total, 1);
    let response = service::request(
        &cache,
        &Request::Search(SearchRequest {
            query: "bad:value".into(),
            ..Default::default()
        }),
    )
    .unwrap();
    assert!(response.error.is_some());
    let second = Command::new(bin)
        .arg("--data-dir")
        .arg(&cache)
        .args(["index", "--root"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(!second.status.success());
    assert!(
        service::request(&cache, &Request::Rescan)
            .unwrap()
            .error
            .is_none()
    );
}
