//! Head-to-head performance benchmarks comparing Rust Hex against published C# Hex targets.
//!
//! Run in release mode for strict latency gates:
//! `cargo test --release --test perf_benchmarks -- --nocapture`

use hex_ide::search::{Excludes, FindOptions, filter_indexed_files, index_files, search_workspace};
use horizon_syntax::{Highlighter, Language};
use horizon_text::TextPosition;
use horizon_ui::editor::CodeEditor;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("{prefix}_{nanos}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp benchmark dir");
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn generate_50k_paths(root: &PathBuf) -> Vec<PathBuf> {
    let dirs = [
        "src/app",
        "src/engine",
        "src/search",
        "src/workspace",
        "src/vcs",
        "src/tools",
        "src/theme",
        "src/hidl_project",
        "samples/super_solstice/scripts",
        "samples/rad_horizon_racer/scripts",
        "samples/solstice_dungeon/scripts",
        "crates/horizon-ui/src",
    ];
    let stems = [
        "controller",
        "renderer",
        "projector",
        "viewport",
        "inspector",
        "pathfinding",
        "tokenizer",
        "navigation",
        "manifest",
        "diagnostics",
        "profiler",
        "scheduler",
    ];
    let exts = ["rs", "hor", "toml", "json", "md"];

    let mut paths = Vec::with_capacity(50_000);
    for i in 0..50_000usize {
        let dir = dirs[i % dirs.len()];
        let stem = stems[(i / dirs.len()) % stems.len()];
        let ext = exts[(i / 144) % exts.len()];
        // With the separators of the system, as walking a folder gives them.
        let file = format!("{dir}/{stem}_{i:05}.{ext}");
        paths.push(root.join(file.replace('/', std::path::MAIN_SEPARATOR_STR)));
    }
    paths.push(root.join("src/engine/rad_car_controller.rs"));
    paths.push(root.join("src/hidl_project/model/samples.rs"));
    paths
}

#[test]
fn perf_scoreboard_suite() {
    let mut rows: Vec<(String, String, String)> = Vec::new();

    // -------------------------------------------------------------------------
    // 1. 50,000-file Quick-Open fuzzy filter latency (target < 1 ms, gate < 5 ms)
    // -------------------------------------------------------------------------
    let fake_root = PathBuf::from(if cfg!(windows) {
        r"D:\bench_repo"
    } else {
        "/bench_repo"
    });
    let paths = generate_50k_paths(&fake_root);
    let idx_start = Instant::now();
    let indexed = index_files(std::slice::from_ref(&fake_root), paths);
    let idx_ms = idx_start.elapsed().as_secs_f64() * 1000.0;

    // What the index weighs, against a `PathBuf` and three `String`s for each file (the layout it
    // had before; allocator overhead is left out, which only flatters that one).
    let arena_bytes = indexed.heap_bytes();
    let separate_bytes: usize = indexed
        .iter()
        .map(|file| {
            let path = file.path().as_os_str().len();
            let texts = 2 * path + file.relative().len() + file.file_name().len();
            texts + size_of::<PathBuf>() + 3 * size_of::<String>() + 2 * size_of::<u64>()
        })
        .sum();
    assert!(
        arena_bytes * 2 < separate_bytes,
        "50k file index holds {arena_bytes} B, expected under half of {separate_bytes} B"
    );
    rows.push((
        "File index 50k memory".to_owned(),
        format!(
            "{:.1} MB ({:.1} MB as separate strings)",
            arena_bytes as f64 / 1_048_576.0,
            separate_bytes as f64 / 1_048_576.0
        ),
        "gate < 1/2".to_owned(),
    ));
    let recency = HashMap::new();

    // Warm-up + measured query pass.
    let _ = filter_indexed_files(&indexed, "radcar", &recency, 50, None);
    let queries = ["radcar", "engvp", "modsam", "dgnai"];
    let qo_start = Instant::now();
    let mut rad_hits = 0usize;
    for q in queries {
        let res = filter_indexed_files(&indexed, q, &recency, 50, None);
        if q == "radcar" {
            rad_hits = res.len();
        }
    }
    let qo_avg_ms = (qo_start.elapsed().as_secs_f64() * 1000.0) / queries.len() as f64;
    assert!(rad_hits > 0, "expected Quick-Open hit for 'radcar'");
    let qo_limit_ms = if cfg!(debug_assertions) { 500.0 } else { 5.0 };
    assert!(
        qo_avg_ms < qo_limit_ms,
        "50k Quick-Open avg {qo_avg_ms:.2} ms exceeded gate {qo_limit_ms:.1} ms"
    );
    rows.push((
        "Quick-Open 50k filter".to_owned(),
        format!("{qo_avg_ms:.3} ms/key (idx {idx_ms:.1} ms)"),
        "target < 1 ms (gate < 5 ms)".to_owned(),
    ));

    // -------------------------------------------------------------------------
    // 2. 220,000-LoC multi-file workspace content search (gate < 25 ms warm)
    // -------------------------------------------------------------------------
    let temp = TempDirGuard::new("hex_perf_search_220k");
    let file_count = 220usize;
    let lines_per_file = 1_000usize;
    let mut total_bytes = 0u64;
    for f in 0..file_count {
        let mut content = String::with_capacity(lines_per_file * 52);
        for l in 0..lines_per_file {
            if f % 44 == 0 && l == 500 {
                content
                    .push_str("    let result = horizon_worker_dispatch_beacon(tick, chunk_id);\n");
            } else {
                content.push_str("    let sample_metric = (tick * 17 + chunk_id * 31) & 0xffff;\n");
            }
        }
        total_bytes += content.len() as u64;
        let path = temp.path.join(format!("mod_{f:03}.rs"));
        fs::write(&path, content).expect("write benchmark corpus file");
    }
    let total_loc = file_count * lines_per_file;
    let total_mb = total_bytes as f64 / (1024.0 * 1024.0);
    let excludes = Excludes::usual();
    let empty_bufs = HashMap::new();
    let opts = FindOptions {
        match_case: false,
        whole_word: true,
        regex: false,
        ..FindOptions::default()
    };

    // Warm OS page cache before measuring steady-state throughput.
    let warm = search_workspace(
        std::slice::from_ref(&temp.path),
        "horizon_worker_dispatch_beacon",
        opts,
        "",
        "",
        false,
        &excludes,
        &empty_bufs,
        None,
    );
    assert_eq!(warm.results.len(), 5, "expected 5 corpus matches");

    let search_start = Instant::now();
    let measured = search_workspace(
        std::slice::from_ref(&temp.path),
        "horizon_worker_dispatch_beacon",
        opts,
        "",
        "",
        false,
        &excludes,
        &empty_bufs,
        None,
    );
    let search_elapsed = search_start.elapsed();
    let search_ms = search_elapsed.as_secs_f64() * 1000.0;
    let search_secs = search_elapsed.as_secs_f64().max(1e-6);
    let loc_per_sec = total_loc as f64 / search_secs;
    let mb_per_sec = total_mb / search_secs;
    assert_eq!(measured.results.len(), 5);
    assert_eq!(measured.files_scanned, file_count);
    let search_limit_ms = if cfg!(debug_assertions) {
        2_500.0
    } else {
        25.0
    };
    assert!(
        search_ms < search_limit_ms,
        "220k-LoC search {search_ms:.2} ms exceeded gate {search_limit_ms:.1} ms"
    );
    rows.push((
        format!("Search {total_loc} LoC ({total_mb:.1} MB)"),
        format!(
            "{search_ms:.2} ms ({:.2}M LoC/s, {mb_per_sec:.0} MB/s)",
            loc_per_sec / 1_000_000.0
        ),
        "gate < 25 ms warm".to_owned(),
    ));

    // -------------------------------------------------------------------------
    // 3. 100,000-line (~4 MB) CodeEditor cold open & single-keystroke latency
    // -------------------------------------------------------------------------
    let editor_lines = 100_000usize;
    let mut big_buf = String::with_capacity(editor_lines * 42);
    for i in 0..editor_lines {
        big_buf.push_str("let value = compute_step(state, ");
        big_buf.push_str(&(i % 1000).to_string());
        big_buf.push_str(");\n");
    }
    let big_mb = big_buf.len() as f64 / (1024.0 * 1024.0);

    let open_start = Instant::now();
    let mut editor = CodeEditor::new(big_buf);
    let open_ms = open_start.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(editor.document().line_count(), editor_lines + 1);

    let mid = TextPosition::new(editor_lines / 2, 0);
    editor.document_mut().set_caret(mid, mid);
    let keystrokes = 100usize;
    let ks_start = Instant::now();
    for _ in 0..keystrokes {
        editor.insert_text("a");
    }
    let ks_us = (ks_start.elapsed().as_secs_f64() * 1_000_000.0) / keystrokes as f64;
    rows.push((
        format!("CodeEditor open ({big_mb:.1} MB)"),
        format!("{open_ms:.2} ms cold"),
        "beat C# Hex baseline".to_owned(),
    ));
    rows.push((
        "CodeEditor keystroke".to_owned(),
        format!("{ks_us:.1} us/key ({keystrokes} edits)"),
        "sub-frame interactive".to_owned(),
    ));

    // -------------------------------------------------------------------------
    // 4. HIDL v1 .hor syntax lexer throughput (horizon_syntax)
    // -------------------------------------------------------------------------
    let hidl_blocks = 5_000usize;
    let hidl_snippet = "\
behaviour StalkerAi(speed: f32 = 90.0) for prefabs.stalker {
    func tick(dt: f32) {
        let dir = normalize(scene.Hero.world_position - me.world_position)
        me.body.velocity = dir * speed
        await 12fr
    }
    // Pathfinding runs off-thread inside a worker isolate.
    let path: list<ivec2> = []
    let accent = 0xff6b8b
}
";
    let hidl_lines = hidl_blocks * hidl_snippet.lines().count();
    let mut hidl_src = String::with_capacity(hidl_blocks * hidl_snippet.len());
    for _ in 0..hidl_blocks {
        hidl_src.push_str(hidl_snippet);
    }
    let hidl_mb = hidl_src.len() as f64 / (1024.0 * 1024.0);
    let highlighter = Highlighter::new(Language::Hidl);

    let lex_start = Instant::now();
    let result = highlighter.highlight(&hidl_src);
    let lex_secs = lex_start.elapsed().as_secs_f64().max(1e-6);
    let lex_ms = lex_secs * 1000.0;
    let lex_lps = hidl_lines as f64 / lex_secs;
    let lex_mbps = hidl_mb / lex_secs;
    assert!(result.line(0).is_some_and(|s| !s.is_empty()));
    rows.push((
        format!("HIDL v1 lexer ({hidl_lines} LoC)"),
        format!(
            "{lex_ms:.2} ms ({:.2}M LoC/s, {lex_mbps:.0} MB/s)",
            lex_lps / 1_000_000.0
        ),
        "high-throughput syntax".to_owned(),
    ));

    println!();
    println!("=== Rust Hex Head-to-Head Performance Scoreboard ===");
    println!("{:<32} | {:<40} | {}", "Benchmark", "Measured", "Target");
    println!("{}", "-".repeat(102));
    for (name, measured, target) in rows {
        println!("{name:<32} | {measured:<40} | {target}");
    }
    println!();
}
