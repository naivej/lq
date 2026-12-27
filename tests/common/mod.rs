//! Shared integration-test harness. Each integration test is a separate crate
//! that uses a subset of these helpers.
#![allow(dead_code)]

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// Integration tests have no lib.rs or main.rs. Keep minimized failing seeds
/// beside each property module so reruns work both locally and in CI.
pub fn property_cases(cases: u32) -> proptest::test_runner::Config {
    use proptest::test_runner::{Config, FileFailurePersistence};
    Config {
        cases,
        failure_persistence: Some(Box::new(FileFailurePersistence::WithSource(
            "proptest-regressions",
        ))),
        ..Config::default()
    }
}

fn next_id() -> u64 {
    SEQ.fetch_add(1, Ordering::Relaxed)
}

pub fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn unique_dir(prefix: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("lq_{prefix}_{}_{}", std::process::id(), next_id()));
    fs::create_dir_all(&path).unwrap_or_else(|e| {
        panic!("failed to create {}: {e}", path.display());
    });
    path
}

/// Isolated `HOME` and `USERPROFILE`; preserve the native Windows home variables.
pub struct IsolatedHome {
    path: PathBuf,
}

impl IsolatedHome {
    pub fn new() -> Self {
        let path = unique_dir("test_home");
        fs::create_dir_all(path.join(".lq")).unwrap_or_else(|e| {
            panic!("failed to create .lq under {}: {e}", path.display());
        });
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn apply_env(&self, cmd: &mut Command) {
        let home = self.path.to_string_lossy();
        cmd.env("HOME", home.as_ref());
        cmd.env("USERPROFILE", home.as_ref());
        // Keep ordinary CLI tests offline even when the user has LyX open.
        // Socket tests override this path with their own endpoint.
        cmd.env("LYXSOCKET", self.path.join("unused-lyxsocket"));
        // Preserve HOMEDRIVE/HOMEPATH on Windows because
        // `find_local_state_root` skips the canonical home using those
        // variables (lessons §7). Overwriting them to the fake HOME makes the
        // real `%USERPROFILE%\.lq` look like a project marker when cwd is under
        // the profile (Windows Temp is).
    }
}

impl Drop for IsolatedHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Temp cwd for a CLI spawn. Default `run_cli` uses this so a later `init`
/// cannot drop `.lq/` on the crate or parent repo root.
pub struct WorkDir {
    path: PathBuf,
}

impl WorkDir {
    pub fn new() -> Self {
        Self {
            path: unique_dir("test_cwd"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Copy a fixture (relative to [`fixtures_root`]) into `work`.
pub fn temp_lyx(work: &WorkDir, relative: &str) -> PathBuf {
    let src = fixtures_root().join(relative);
    let name = src.file_name().unwrap_or_else(|| {
        panic!("fixture path has no file name: {}", src.display());
    });
    let dest = work.path().join(name);
    fs::copy(&src, &dest).unwrap_or_else(|e| {
        panic!("copy {} -> {}: {e}", src.display(), dest.display());
    });
    dest
}

pub struct CliOutput {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

impl CliOutput {
    fn from_output(output: Output) -> Self {
        Self {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            code: output.status.code().unwrap_or(1),
        }
    }
}

fn lq_bin() -> &'static str {
    env!("CARGO_BIN_EXE_lq")
}

/// Spawn the Rust `lq` binary with an isolated home and temp cwd.
pub fn run_cli(args: &[&str]) -> CliOutput {
    let home = IsolatedHome::new();
    let work = WorkDir::new();
    run_cli_with(args, &home, work.path())
}

pub fn run_cli_with(args: &[&str], home: &IsolatedHome, cwd: &Path) -> CliOutput {
    run_cli_with_env(args, home, cwd, &[])
}

pub fn run_cli_with_env(
    args: &[&str],
    home: &IsolatedHome,
    cwd: &Path,
    extra_env: &[(&str, &str)],
) -> CliOutput {
    let mut cmd = Command::new(lq_bin());
    cmd.args(args).current_dir(cwd);
    home.apply_env(&mut cmd);
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    let output = cmd.output().unwrap_or_else(|e| {
        panic!("failed to spawn {}: {e}", lq_bin());
    });
    CliOutput::from_output(output)
}

/// Spawn with HOME/USERPROFILE cleared (local init without a home).
pub fn run_cli_no_home(args: &[&str], cwd: &Path) -> CliOutput {
    let mut cmd = Command::new(lq_bin());
    cmd.args(args).current_dir(cwd);
    cmd.env("HOME", "");
    cmd.env("USERPROFILE", "");
    cmd.env("LYXSOCKET", cwd.join("unused-lyxsocket"));
    let output = cmd.output().unwrap_or_else(|e| {
        panic!("failed to spawn {}: {e}", lq_bin());
    });
    CliOutput::from_output(output)
}

pub fn json_stdout(out: &CliOutput) -> Value {
    serde_json::from_str(out.stdout.trim()).unwrap_or_else(|e| {
        panic!(
            "invalid JSON ({e}), exit {}: {}\nstderr: {}",
            out.code, out.stdout, out.stderr
        );
    })
}

/// `layoutsDir` from the host `~/.lq/config.json` (Deno `helpers.ts`).
pub fn host_layouts_dir() -> Option<String> {
    let real_home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    let text = fs::read_to_string(PathBuf::from(real_home).join(".lq/config.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v.get("layoutsDir")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

pub fn path_arg(path: &Path) -> &str {
    path.to_str()
        .unwrap_or_else(|| panic!("path is not utf-8: {}", path.display()))
}

pub fn json_warnings(v: &Value) -> Vec<String> {
    v["warnings"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|w| w.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Isolated HOME + cwd with Deno mutation-test config (`refresh: none`, tracking off).
pub struct MutationSession {
    pub home: IsolatedHome,
    pub work: WorkDir,
}

impl MutationSession {
    pub fn new() -> Self {
        Self::with_config(json!({}))
    }

    pub fn with_config(overrides: Value) -> Self {
        let home = IsolatedHome::new();
        let work = WorkDir::new();
        let mut cfg = json!({
            "refresh": "none",
            "trackChanges": false,
        });
        if let Some(dir) = host_layouts_dir() {
            cfg["layoutsDir"] = json!(dir);
        }
        if let Value::Object(base) = &mut cfg
            && let Value::Object(over) = overrides
        {
            for (k, v) in over {
                base.insert(k, v);
            }
        }
        fs::write(home.path().join(".lq/config.json"), cfg.to_string()).unwrap();
        Self { home, work }
    }

    pub fn tracked(author: &str) -> Self {
        Self::with_config(json!({
            "trackChanges": true,
            "authorName": author,
        }))
    }

    pub fn run(&self, args: &[&str]) -> Value {
        json_stdout(&run_cli_with(args, &self.home, self.work.path()))
    }

    pub fn run_stdin(&self, args: &[&str], input: &str) -> Value {
        self.pipe_input(args, |mut pipe| pipe.write_all(input.as_bytes()).unwrap())
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(lq_bin());
        command.args(args).current_dir(self.work.path());
        self.home.apply_env(&mut command);
        command
    }

    pub fn pipe_input(&self, args: &[&str], feed: impl FnOnce(std::process::ChildStdin)) -> Value {
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        feed(child.stdin.take().unwrap());
        json_stdout(&CliOutput::from_output(child.wait_with_output().unwrap()))
    }

    pub fn run_env(&self, args: &[&str], extra_env: &[(&str, &str)]) -> Value {
        json_stdout(&run_cli_with_env(
            args,
            &self.home,
            self.work.path(),
            extra_env,
        ))
    }

    /// Deno `writeTempLyx`.
    pub fn write_lyx(&self, name: &str, body: &str, header: &str) -> PathBuf {
        let path = self.work.path().join(name);
        fs::write(
            &path,
            format!(
                "#LyX 2.5 created this file.\n\
                 \\begin_document\n\
                 \\begin_header\n\
                 {header}\
                 \\end_header\n\
                 \\begin_body\n\
                 {body}\
                 \\end_body\n\
                 \\end_document\n"
            ),
        )
        .unwrap();
        path
    }

    pub fn write_file(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.work.path().join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, contents).unwrap();
        path
    }

    pub fn copy_fixture(&self, relative: &str, dest_name: &str) -> PathBuf {
        let src = fixtures_root().join(relative);
        let dest = self.work.path().join(dest_name);
        fs::copy(&src, &dest).unwrap_or_else(|e| {
            panic!("copy {} -> {}: {e}", src.display(), dest.display());
        });
        dest
    }

    pub fn template(&self, dest_name: &str) -> PathBuf {
        self.copy_fixture("my_template.lyx", dest_name)
    }
}

/// Deno `deletedRegionContainsInset`.
pub fn deleted_region_contains_inset(text: &str) -> bool {
    let mut markers: Vec<(usize, &str)> = Vec::new();
    let mut search = 0;
    while let Some(rel) = text[search..].find("\\change_") {
        let abs = search + rel;
        let rest = &text[abs + 8..];
        let kind = if rest.starts_with("deleted") {
            "deleted"
        } else if rest.starts_with("inserted") {
            "inserted"
        } else if rest.starts_with("unchanged") {
            "unchanged"
        } else {
            search = abs + 8;
            continue;
        };
        markers.push((abs, kind));
        search = abs + 8 + kind.len();
    }
    for (i, &(start_idx, kind)) in markers.iter().enumerate() {
        if kind != "deleted" {
            continue;
        }
        let start = start_idx + "\\change_deleted".len();
        for &(end_idx, end_kind) in &markers[i + 1..] {
            if end_kind == "unchanged" || end_kind == "inserted" {
                if text[start..end_idx].contains("\\begin_inset") {
                    return true;
                }
                break;
            }
        }
    }
    false
}
