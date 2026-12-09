//! Executable repository invariants migrated from prose rules in AGENTS.md and lessons_learned.md.

use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};
use syn::{Expr, Lit};

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn walk_rs(dir: &Path, visit: &mut impl FnMut(&Path, &str)) {
    walk_text_files(dir, "rs", visit);
}

fn walk_text_files(dir: &Path, extension: &str, visit: &mut impl FnMut(&Path, &str)) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) == Some("generated") {
                continue;
            }
            walk_text_files(&path, extension, visit);
        } else if path.extension().and_then(|e| e.to_str()) == Some(extension) {
            let text = fs::read_to_string(&path).unwrap();
            visit(&path, &text);
        }
    }
}

fn string_literal(expr: &Expr) -> Option<String> {
    let Expr::Lit(literal) = expr else {
        return None;
    };
    match &literal.lit {
        Lit::Str(value) => Some(value.value()),
        _ => None,
    }
}

fn parse_rust(path: &Path, text: &str) -> syn::File {
    syn::parse_file(text).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// AGENTS.md: `lq/CHANGELOG.md` must have a non-empty `## <version>` section matching `Cargo.toml`.
#[test]
fn changelog_has_non_empty_entry_for_cargo_version() {
    let version = env!("CARGO_PKG_VERSION");
    let changelog_path = crate_root().join("CHANGELOG.md");
    let text = fs::read_to_string(&changelog_path).expect("read lq/CHANGELOG.md");

    let mut found = false;
    let mut body = String::new();
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("## ") {
            if found {
                break;
            }
            let heading_version = rest.split_whitespace().next().unwrap_or("");
            if heading_version == version {
                found = true;
            }
            continue;
        }
        if found {
            body.push_str(line);
            body.push('\n');
        }
    }

    assert!(
        found,
        "CHANGELOG.md has no '## {version}' entry matching Cargo.toml version {version}"
    );
    assert!(
        !body.trim().is_empty(),
        "CHANGELOG.md entry for '## {version}' is empty"
    );
}

/// Tests use fixtures or mocks for LyX and tex2lyx.
#[test]
fn no_direct_lyx_invocations_in_rust() {
    struct CommandCheck<'a>(&'a Path);
    impl<'ast> Visit<'ast> for CommandCheck<'_> {
        fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
            if let Expr::Path(function) = call.func.as_ref()
                && function
                    .path
                    .segments
                    .iter()
                    .rev()
                    .take(2)
                    .map(|segment| &segment.ident)
                    .eq(["new", "Command"])
                && let Some(command) = call.args.first().and_then(string_literal)
            {
                let program = command.rsplit(['/', '\\']).next().unwrap_or_default();
                assert!(
                    !["lyx", "lyx.exe", "tex2lyx", "tex2lyx.exe"]
                        .iter()
                        .any(|name| program.eq_ignore_ascii_case(name)),
                    "{} directly invokes '{command}' (use a fixture or mock)",
                    self.0.display()
                );
            }
            visit::visit_expr_call(self, call);
        }
    }
    for dir in [crate_root().join("src"), crate_root().join("tests")] {
        walk_rs(&dir, &mut |path, text| {
            CommandCheck(path).visit_file(&parse_rust(path, text))
        });
    }
}

/// lessons §13: Never use `Instant::now().elapsed()` as a unique id (elapsed is ~0, collides in parallel).
#[test]
fn no_instant_elapsed_used_as_id() {
    let self_file = Path::new(file!()).file_name();
    for dir in [crate_root().join("src"), crate_root().join("tests")] {
        walk_rs(&dir, &mut |path, text| {
            if path.file_name() == self_file {
                return;
            }
            for (idx, line) in text.lines().enumerate() {
                assert!(
                    !line.contains("Instant::now().elapsed()"),
                    "{}:{} uses Instant::now().elapsed() (use an atomic counter instead)",
                    path.display(),
                    idx + 1
                );
            }
        });
    }
}

/// lessons §2: Hand-written `.lyx` test fixtures must use `\author <id> "<name>"`, never `\begin_author`.
#[test]
fn no_begin_author_block_in_tests() {
    let tests_dir = crate_root().join("tests");
    let self_file = Path::new(file!()).file_name();
    walk_rs(&tests_dir, &mut |path, text| {
        if path.file_name() == self_file {
            return;
        }
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            assert!(
                !line.contains("\\begin_author"),
                "{}:{} uses invalid '\\begin_author' block (LyX uses plain '\\author <id> \"<name>\"' lines)",
                path.display(),
                idx + 1
            );
        }
    });
    walk_text_files(&tests_dir.join("fixtures"), "lyx", &mut |path, text| {
        for (idx, line) in text.lines().enumerate() {
            assert_ne!(
                line.split_whitespace().next(),
                Some("\\begin_author"),
                "{}:{} uses an invalid author block",
                path.display(),
                idx + 1
            );
        }
    });
}

/// lessons §5: Never match an HTML class with an exact `class="x"` substring in production code.
#[test]
fn no_exact_html_class_substring_match_in_src() {
    struct HtmlClassCheck<'a>(&'a Path);
    impl<'ast> Visit<'ast> for HtmlClassCheck<'_> {
        fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
            if !module.attrs.iter().any(|attr| {
                matches!(&attr.meta, syn::Meta::List(list) if list.path.is_ident("cfg") && list.tokens.to_string() == "test")
            }) {
                visit::visit_item_mod(self, module);
            }
        }

        fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
            assert!(
                call.method != "contains"
                    || !call
                        .args
                        .first()
                        .and_then(string_literal)
                        .is_some_and(|value| {
                            value.starts_with("class=\"") || value.starts_with("class='")
                        }),
                "{} uses exact HTML class substring matching",
                self.0.display()
            );
            visit::visit_expr_method_call(self, call);
        }
    }
    walk_rs(&crate_root().join("src"), &mut |path, text| {
        HtmlClassCheck(path).visit_file(&parse_rust(path, text));
    });
}

/// lessons §7 / §13: Process-wide `env::set_var` / `env::remove_var` races parallel tests.
/// Forbidden in `src/`; allowed only in audited dedicated test files.
#[test]
fn no_unisolated_process_env_mutation() {
    let src_dir = crate_root().join("src");
    walk_rs(&src_dir, &mut |path, text| {
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            assert!(
                !line.contains("env::set_var(") && !line.contains("env::remove_var("),
                "{}:{} mutates process env in src/ (pass env explicitly or use Command::env)",
                path.display(),
                idx + 1
            );
        }
    });

    let tests_dir = crate_root().join("tests");
    let self_file = Path::new(file!()).file_name();
    let allowed_test_files = ["refresh_test.rs", "refresh_win_mock.rs", "preview_test.rs"];
    walk_rs(&tests_dir, &mut |path, text| {
        if path.file_name() == self_file {
            return;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if allowed_test_files.contains(&name) {
            return;
        }
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            assert!(
                !line.contains("env::set_var(") && !line.contains("env::remove_var("),
                "{}:{} mutates process env inside a shared test binary (use Command::env or a dedicated test binary)",
                path.display(),
                idx + 1
            );
        }
    });
}

/// lessons §5: Rust `\` string line continuations eat leading spaces on the next line,
/// silently stripping indent in user-facing CLI error messages.
#[test]
fn no_backslash_continuation_eating_indent_in_cli_strings() {
    let cli_dir = crate_root().join("src/cli");
    walk_rs(&cli_dir, &mut |path, text| {
        let lines: Vec<&str> = text.lines().collect();
        for i in 0..lines.len().saturating_sub(1) {
            let cur = lines[i].trim_end_matches('\r');
            let next = lines[i + 1];
            if cur.ends_with("\\n\\") && next.starts_with(' ') {
                panic!(
                    "{}:{} uses `\\n\\` line continuation before indented text (Rust eats leading spaces)",
                    path.display(),
                    i + 1
                );
            }
        }
    });
}

/// Catch empty diagnostic literals even when tests do not exercise that path.
#[test]
fn cli_errors_have_non_empty_code_and_message() {
    struct ErrorCheck<'a>(&'a Path);
    impl<'ast> Visit<'ast> for ErrorCheck<'_> {
        fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
            if let Expr::Path(function) = call.func.as_ref()
                && function
                    .path
                    .segments
                    .iter()
                    .rev()
                    .take(2)
                    .map(|segment| &segment.ident)
                    .eq(["new", "CliError"])
            {
                for value in call.args.iter().take(2).filter_map(string_literal) {
                    assert!(
                        !value.trim().is_empty(),
                        "{} constructs an empty CliError code or message",
                        self.0.display()
                    );
                }
            }
            visit::visit_expr_call(self, call);
        }
    }
    walk_rs(&crate_root().join("src/cli"), &mut |path, text| {
        ErrorCheck(path).visit_file(&parse_rust(path, text));
    });
}
