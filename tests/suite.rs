use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_CASE_ID: AtomicUsize = AtomicUsize::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn collect_ts_files(
    dir: &Path,
    rel: &Path,
    out: &mut Vec<PathBuf>,
    skip_dirs: &[&str],
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let entry = entry.expect("failed to read directory entry");
        let path = entry.path();
        let file_name = entry.file_name();
        let rel_path = rel.join(&file_name);
        if path.is_dir() {
            let name = file_name.to_string_lossy();
            if skip_dirs.iter().any(|skip| *skip == name) {
                continue;
            }
            collect_ts_files(&path, &rel_path, out, skip_dirs);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("ts") {
            out.push(rel_path);
        }
    }
}

fn create_case_dir(temp_root: &Path) -> PathBuf {
    let id = NEXT_CASE_ID.fetch_add(1, Ordering::Relaxed);
    let dir = temp_root.join(format!("case-{id}"));
    fs::create_dir_all(&dir).expect("failed to create case directory");
    dir
}

fn compile(
    bin: &Path,
    root: &Path,
    input: &Path,
    output: &Path,
    debug_memory: bool,
) -> Result<std::process::Output, String> {
    let mut command = Command::new(bin);
    command
        .current_dir(root)
        .arg("-i")
        .arg(input)
        .arg("-o")
        .arg(output);
    if debug_memory {
        command.arg("--debug-memory");
    }
    command
        .output()
        .map_err(|err| format!("failed to invoke compiler: {err}"))
}

fn parse_live(line: &str) -> Option<usize> {
    let idx = line.rfind("(live=")?;
    let rest = &line[idx + "(live=".len()..];
    let end = rest.find(')')?;
    rest[..end].parse().ok()
}

fn read_expected_error(input: &Path) -> Result<String, String> {
    let source = fs::read_to_string(input)
        .map_err(|err| format!("failed to read {}: {err}", input.display()))?;
    let first_line = source.lines().next().unwrap_or("");
    let Some(rest) = first_line.strip_prefix("// expect-error:") else {
        return Err(format!(
            "{} first line must start with '// expect-error:'",
            input.display()
        ));
    };
    let expected = rest.trim();
    if expected.is_empty() {
        return Err(format!(
            "{} has an empty expect-error annotation",
            input.display()
        ));
    }
    Ok(expected.to_string())
}

fn run_passing(
    bin: &Path,
    root: &Path,
    tests_dir: &Path,
    temp_root: &Path,
    rel: &Path,
    bless: bool,
) -> Result<(), String> {
    let input = tests_dir.join(rel);
    let case_dir = create_case_dir(temp_root);
    let prog = case_dir.join("prog");
    let compile_out = compile(bin, root, &input, &prog, true)?;
    if compile_out.status.code() != Some(0) {
        return Err(format!(
            "compilation failed ({})\nstdout:\n{}\nstderr:\n{}",
            compile_out.status,
            String::from_utf8_lossy(&compile_out.stdout),
            String::from_utf8_lossy(&compile_out.stderr)
        ));
    }

    let run_out = Command::new(&prog)
        .output()
        .map_err(|err| format!("failed to run {}: {err}", prog.display()))?;
    if run_out.status.code() != Some(0) {
        return Err(format!(
            "program failed (status: {})\nstdout:\n{}\nstderr:\n{}",
            run_out.status,
            String::from_utf8_lossy(&run_out.stdout),
            String::from_utf8_lossy(&run_out.stderr)
        ));
    }

    let program_out = String::from_utf8(run_out.stdout)
        .map_err(|err| format!("program stdout was not valid UTF-8: {err}"))?;
    let stderr = String::from_utf8(run_out.stderr)
        .map_err(|err| format!("program stderr was not valid UTF-8: {err}"))?;
    let mut allocs = 0usize;
    let mut frees = 0usize;
    let mut last_live = None;
    for line in stderr.split_inclusive('\n') {
        let is_alloc = line.starts_with("[alloc] ");
        let is_free = line.starts_with("[free] ");
        let is_memory = is_alloc
            || is_free
            || line.starts_with("[retain] ")
            || line.starts_with("[release] ");
        if !is_memory {
            if !line.trim().is_empty() {
                return Err(format!("unexpected non-memory stderr output:\n{stderr}"));
            }
            continue;
        }
        if is_alloc {
            allocs += 1;
        }
        if is_free {
            frees += 1;
        }
        if is_alloc || is_free {
            let Some(live) = parse_live(line) else {
                return Err(format!(
                    "malformed memory line: {line:?}\nfull stderr:\n{stderr}"
                ));
            };
            last_live = Some(live);
        }
    }

    if allocs != frees {
        return Err(format!(
            "memory leak: allocs={allocs}, frees={frees}\nprogram output:\n{program_out}"
        ));
    }
    if allocs > 0 && last_live != Some(0) {
        return Err(format!(
            "memory leak: allocs={allocs}, last_live={last_live:?}\nprogram output:\n{program_out}"
        ));
    }

    let expected_path = tests_dir
        .join("expected")
        .join(rel.with_extension("out"));
    if bless {
        if let Some(parent) = expected_path.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                format!(
                    "failed to create snapshot directory {}: {err}",
                    parent.display()
                )
            })?;
        }
        fs::write(&expected_path, &program_out).map_err(|err| {
            format!(
                "failed to write snapshot {}: {err}",
                expected_path.display()
            )
        })?;
    } else {
        let expected = fs::read_to_string(&expected_path).map_err(|err| {
            format!(
                "failed to read expected snapshot {}: {err}\nRun with BLESS=1 to generate snapshots.",
                expected_path.display()
            )
        })?;
        if expected != program_out {
            return Err(format!(
                "snapshot mismatch for {}\nexpected:\n---\n{expected}\n---\nactual:\n---\n{program_out}\n---",
                rel.display()
            ));
        }
    }

    Ok(())
}

fn run_compile_fail(
    bin: &Path,
    root: &Path,
    tests_dir: &Path,
    temp_root: &Path,
    rel: &Path,
) -> Result<(), String> {
    let input = tests_dir.join(rel);
    let expected_err = read_expected_error(&input)?;
    let case_dir = create_case_dir(temp_root);
    let prog = case_dir.join("prog");
    let compile_out = compile(bin, root, &input, &prog, false)?;
    if compile_out.status.success() {
        return Err(format!(
            "compilation unexpectedly succeeded\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&compile_out.stdout),
            String::from_utf8_lossy(&compile_out.stderr)
        ));
    }
    let stderr = String::from_utf8_lossy(&compile_out.stderr);
    if !stderr.contains(&expected_err) {
        return Err(format!(
            "compile-fail stderr did not contain {expected_err:?}\nfull stderr:\n{stderr}"
        ));
    }
    Ok(())
}

fn run_runtime_fail(
    bin: &Path,
    root: &Path,
    tests_dir: &Path,
    temp_root: &Path,
    rel: &Path,
) -> Result<(), String> {
    let input = tests_dir.join(rel);
    let expected_err = read_expected_error(&input)?;
    let case_dir = create_case_dir(temp_root);
    let prog = case_dir.join("prog");
    let compile_out = compile(bin, root, &input, &prog, false)?;
    if compile_out.status.code() != Some(0) {
        return Err(format!(
            "compilation failed unexpectedly ({})\nstdout:\n{}\nstderr:\n{}",
            compile_out.status,
            String::from_utf8_lossy(&compile_out.stdout),
            String::from_utf8_lossy(&compile_out.stderr)
        ));
    }

    let run_out = Command::new(&prog)
        .output()
        .map_err(|err| format!("failed to run {}: {err}", prog.display()))?;
    let stderr = String::from_utf8_lossy(&run_out.stderr);
    if run_out.status.code() != Some(1) {
        return Err(format!(
            "runtime-fail expected exit code 1, got status: {} (code={:?})\nstdout:\n{}\nstderr:\n{}",
            run_out.status,
            run_out.status.code(),
            String::from_utf8_lossy(&run_out.stdout),
            stderr
        ));
    }
    if !stderr.contains(&expected_err) {
        return Err(format!(
            "runtime-fail stderr did not contain {expected_err:?}\nstatus: {} (code={:?})\nfull stderr:\n{stderr}",
            run_out.status,
            run_out.status.code()
        ));
    }
    Ok(())
}

#[test]
fn suite() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let bin = Path::new(env!("CARGO_BIN_EXE_rust-ts-compiler"));
    let tests_dir = root.join("test");
    let filter = std::env::var("TEST_FILTER").ok();
    let bless = std::env::var_os("BLESS").is_some();

    let temp_root = std::env::temp_dir().join(format!(
        "rust-ts-compiler-tests-{}",
        std::process::id()
    ));
    if temp_root.exists() {
        fs::remove_dir_all(&temp_root).expect("failed to remove stale temp directory");
    }
    let _temp_guard = TempDirGuard {
        path: temp_root.clone(),
    };
    fs::create_dir_all(&temp_root).expect("failed to create temp directory");

    let mut passing = Vec::new();
    collect_ts_files(
        &tests_dir,
        Path::new(""),
        &mut passing,
        &["expected", "compile-fail", "runtime-fail"],
    );
    passing.sort();

    let mut compile_fail = Vec::new();
    collect_ts_files(
        &tests_dir.join("compile-fail"),
        Path::new("compile-fail"),
        &mut compile_fail,
        &[],
    );
    compile_fail.sort();

    let mut runtime_fail = Vec::new();
    collect_ts_files(
        &tests_dir.join("runtime-fail"),
        Path::new("runtime-fail"),
        &mut runtime_fail,
        &[],
    );
    runtime_fail.sort();

    let matches_filter = |rel: &Path| {
        filter
            .as_ref()
            .is_none_or(|value| rel.to_string_lossy().contains(value))
    };

    let mut passed = 0usize;
    let mut failures = Vec::new();

    for rel in passing.iter().filter(|rel| matches_filter(rel)) {
        match run_passing(
            bin,
            root,
            &tests_dir,
            &temp_root,
            rel,
            bless,
        ) {
            Ok(()) => passed += 1,
            Err(err) => failures.push(format!("FAIL passing {}:\n{err}", rel.display())),
        }
    }

    for rel in compile_fail.iter().filter(|rel| matches_filter(rel)) {
        match run_compile_fail(bin, root, &tests_dir, &temp_root, rel) {
            Ok(()) => passed += 1,
            Err(err) => failures.push(format!("FAIL compile-fail {}:\n{err}", rel.display())),
        }
    }

    for rel in runtime_fail.iter().filter(|rel| matches_filter(rel)) {
        match run_runtime_fail(bin, root, &tests_dir, &temp_root, rel) {
            Ok(()) => passed += 1,
            Err(err) => failures.push(format!("FAIL runtime-fail {}:\n{err}", rel.display())),
        }
    }

    if failures.is_empty() {
        println!("summary: {passed} passed, 0 failed");
    } else {
        let failed = failures.len();
        panic!(
            "{}\n\nsummary: {passed} passed, {failed} failed",
            failures.join("\n\n")
        );
    }
}
