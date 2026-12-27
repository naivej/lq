use super::*;
use proptest::prelude::*;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

const COLUMNS: (&str, &str) = ("LQ_PREVIEW_FORMAT", "lyx-preview/columns-1");
const STREAM: (&str, &str) = ("LQ_PREVIEW_HTML", "raw-1");
const SESSION: (&str, &str) = ("LQ_PREVIEW_SESSION", "frames-1");

struct Session {
    child: Child,
    frames: Receiver<Vec<u8>>,
}

impl Session {
    fn start(env: &MutationSession, file: &Path) -> Self {
        let first = env.work.path().join("render-first");
        fs::create_dir(&first).unwrap();
        let mut child = env
            .command(&["preview", path_arg(file)])
            .envs([COLUMNS, STREAM, SESSION])
            .env("APPDATA", env.home.path())
            .env("LQ_PREVIEW_ASSET_DIR", first)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (sender, frames) = mpsc::channel();
        let stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            let mut input = BufReader::new(stdout);
            loop {
                let mut bytes = Vec::new();
                if input.read_until(0xff, &mut bytes).unwrap_or(0) == 0
                    || sender.send(bytes).is_err()
                {
                    break;
                }
            }
        });
        Self { child, frames }
    }

    fn next(&self) -> Vec<u8> {
        self.frames
            .recv_timeout(Duration::from_secs(15))
            .expect("incomplete Preview response")
    }

    fn stop(mut self) -> std::process::ExitStatus {
        drop(self.child.stdin.take());
        assert!(matches!(
            self.frames.recv_timeout(Duration::from_secs(15)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        self.child.wait().unwrap()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Release the private cwd even when a property fails or times out.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn refresh(i: usize) -> serde_json::Value {
    json!({
        "assets": format!("render-{i}"),
        "offers": {"previous":"", "checks":"", "indexes":"", "icons":""},
    })
}

// Replacing a read dependency by byte length and timestamp alone must
// never keep stale definitions alive.
fn rewrite(path: &Path, text: &str) {
    let stamp = fs::metadata(path).and_then(|m| m.modified()).ok();
    fs::write(path, text).unwrap();
    if let Some(stamp) = stamp {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
    }
}

proptest! {
    #![proptest_config(crate::common::property_cases(10))]

    #[test]
    fn each_response_matches_a_fresh_reader_after_saves_and_configuration_changes(
        revisions in
            prop::collection::vec((any::<bool>(), any::<bool>(), "[a-z𝔸∫字]{1,15}"), 2..6),
    ) {
        let env = MutationSession::new();
        let file = env.work.path().join("book.lyx");
        let args = ["preview", path_arg(&file)];
        let mut process: Option<Session> = None;
        for (i, (lines, broken, word)) in revisions.into_iter().enumerate() {
            let header = "\\textclass article\n";
            env.write_file(".lq/config.json", &json!({"sourceLines":lines}).to_string());
            env.write_lyx(
                "child.lyx",
                &format!("\\begin_layout Standard\nChild {word}\n\\end_layout\n"),
                header,
            );
            let body = format!(
                "\\begin_layout Section\nVersion {i}\0{word}\n\\end_layout\n\
                \\begin_layout Standard\n\\begin_inset CommandInset include\nLatexCommand input\nfilename \"child.lyx\"\n\\end_inset\n\\end_layout\n"
            );
            env.write_lyx("book.lyx", &body, header);
            if broken {
                let source = fs::read_to_string(&file)
                    .unwrap()
                    .replacen("\\end_layout\n", "", 1);
                fs::write(&file, source).unwrap();
            }
            let dir = env.work.path().join(format!("render-{i}"));
            fs::create_dir(&dir).unwrap();
            if let Some(session) = &mut process {
                writeln!(session.child.stdin.as_mut().unwrap(), "{}", refresh(i)).unwrap();
            } else {
                process = Some(Session::start(&env, &file));
            }
            let mut frame = process.as_ref().unwrap().next();
            prop_assert_eq!(frame.pop(), Some(0xff));
            let expected = crate::common::run_cli_with_env(
                &args,
                &env.home,
                env.work.path(),
                &[COLUMNS, STREAM, ("LQ_PREVIEW_ASSET_DIR", path_arg(&dir)), ("APPDATA",path_arg(env.home.path()))],
            );
            prop_assert_eq!(expected.code, 0);
            prop_assert_eq!(String::from_utf8(frame).unwrap(), expected.stdout);
        }
        prop_assert!(process.unwrap().stop().success());
    }

    #[test]
    fn malformed_followups_cannot_change_the_document_or_leave_the_private_root(
        invalid in prop::sample::select(vec![
            "..",
            "nested/render-test",
            "render-..",
            "render-/dir",
            "render-\\dir",
            "other",
            "render-missing",
            "render-1\0",
            "render-1.",
        ]),
        mode in 0..5u8,
    ) {
        let env = MutationSession::new();
        let file = env.write_lyx("a.lyx", PARAGRAPHS, "\\textclass article\n");
        let mut session = Session::start(&env, &file);
        prop_assert_eq!(session.next().pop(), Some(0xff));
        fs::create_dir(env.work.path().join("render-1")).unwrap();
        let mut request = refresh(1);
        match mode {
            0 => request["file"] = json!("other.lyx"),
            1 => request["assets"] = json!(invalid),
            2 => request["assets"] = json!(path_arg(env.home.path())),
            3 => request["offers"]["indexes"] = json!("f".repeat(32768)),
            _ => request["offers"]["command"] = json!("delete"),
        }
        if let Err(error) = writeln!(session.child.stdin.as_mut().unwrap(), "{}", request) {
            // Oversized requests can be refused before the last write finishes.
            prop_assert_eq!(mode, 3);
            prop_assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
        }
        drop(session.child.stdin.take());
        let error = session.next();
        let failure: serde_json::Value = serde_json::from_slice(&error).unwrap();
        prop_assert_eq!(&failure["code"], "PREVIEW_ERROR");
        prop_assert!(!session.stop().success());

        let public = env.run(&["preview", path_arg(&file)]);
        prop_assert_eq!(
            public,
            env.run_env(&["preview", path_arg(&file)], &[SESSION, COLUMNS, STREAM])
        );
    }

    #[test]
    fn raster_check_offers_distinguish_a_first_page_from_an_older_host(
        width in 1..1600u32,
        source in "[A-Za-z0-9]{3,25}",
    ) {
        let env = MutationSession::new();
        let file = env.write_lyx("image.lyx", "\\begin_layout Standard\n\\begin_inset Graphics\n\tfilename figure.eps\n\\end_inset\n\\end_layout\n", "\\textclass article\n");
        env.write_file("figure.eps", &source);
        let cache = env.work.path().join(".lq/cache/raster");
        fs::create_dir_all(&cache).unwrap();
        let name = format!("{}-d120-p0c.png", lq::hash_text(&source));
        let png = fs::File::create(cache.join(&name)).unwrap();
        let mut writer = png::Encoder::new(png, width, 1).write_header().unwrap();
        writer.write_image_data(&vec![0; width as usize]).unwrap();
        writer.finish().unwrap();

        for offer in [false, true] {
            let dir = env
                .work
                .path()
                .join(if offer { "render-first" } else { "render-old" });
            fs::create_dir(&dir).unwrap();
            let mut command = env.command(&["preview", path_arg(&file)]);
            command
                .envs([COLUMNS, STREAM])
                .env("LQ_PREVIEW_ASSET_DIR", &dir)
                .env_remove("LQ_PREVIEW_PREVIOUS_ASSETS")
                .env_remove("LQ_PREVIEW_SESSION");
            if offer {
                command.env("LQ_PREVIEW_PREVIOUS_ASSETS", "");
            }
            let render = command.output().unwrap();
            let trailer = render.stdout.rsplit(|b| *b == 0).next().unwrap();
            let data: serde_json::Value = serde_json::from_slice(trailer).unwrap();
            prop_assert!(dir.join(&name).is_file());
            prop_assert_eq!(
                data.get("rasterChecks").map(|s| s.as_str().unwrap().len()),
                offer.then_some(64)
            );
        }
    }

    #[test]
    fn next_save_observes_layout_precedence_and_shortcuts_despite_identical_timestamps(
        choices in prop::collection::vec((0..5u8, 1..7u8, 0..27u8), 5..12),
    ) {
        let env = MutationSession::new();
        let user = env
            .home
            .path()
            .join(if cfg!(windows) { "LyX25" } else { ".lyx" });
        let layouts = user.join("layouts");
        let bind = user.join("bind");
        fs::create_dir_all(&layouts).unwrap();
        fs::create_dir_all(&bind).unwrap();
        let overlay = env.work.path().join("custom");
        fs::create_dir(&overlay).unwrap();
        env.write_file(
            ".lq/config.json",
            &json!({"layoutsDir":overlay}).to_string(),
        );
        fs::write(layouts.join("burst.layout"), "Input base.inc\n").unwrap();
        // Keep one unrelated shortcut when saved.bind disappears. Without
        // system bindings, an empty keymap displays the raw command name.
        fs::write(
            bind.join("user.bind"),
            "\\bind \"F1\" \"help-open UserGuide\"\n\\bind_file saved.bind\n",
        )
        .unwrap();
        let mut session: Option<Session> = None;
        let tag = |k| format!("Style Topic\n  HTMLTag h{k}\n  TocLevel {k}\nEnd\n");
        let body = "\\begin_layout Topic\nHeading\n\\end_layout\n\
                    \\begin_layout Standard\n\\begin_inset Info\ntype \"shortcut\"\narg \"burst-test\"\n\\end_inset\n\\end_layout\n";
        let mut changes = vec![
            (0, 1, 0),
            (0, 2, 1),
            (1, 3, 2),
            (2, 4, 26),
            (3, 5, 25),
            (4, 6, 18),
        ];
        changes.extend(choices);
        for (i, (layer, level, key)) in changes.into_iter().enumerate() {
            let header = if layer == 3 {
                "\\textclass burst\n\\begin_modules\nselected\n\\end_modules\n".to_owned()
            } else if layer == 4 {
                format!(
                    "\\textclass burst\n\\begin_local_layout\n{}\\end_local_layout\n",
                    tag(level)
                )
            } else {
                "\\textclass burst\n".to_owned()
            };
            let document = env.write_lyx("burst.lyx", body, &header);
            rewrite(
                &layouts.join("base.inc"),
                &tag(if layer == 0 { level } else { 1 }),
            );
            for (name, active) in [
                ("base.inc", layer == 1),
                ("selected.module", layer == 2 || layer == 3),
            ] {
                let path = overlay.join(name);
                if active {
                    rewrite(&path, &tag(level));
                } else if path.exists() {
                    fs::remove_file(path).unwrap();
                }
            }
            let keys = bind.join("saved.bind");
            if key == 26 {
                if keys.exists() {
                    fs::remove_file(keys).unwrap();
                }
            } else {
                rewrite(
                    &keys,
                    &format!("\\bind \"C-{}\" \"burst-test\"\n", char::from(b'a' + key)),
                );
            }
            if let Some(session) = &mut session {
                fs::create_dir(env.work.path().join(format!("render-{i}"))).unwrap();
                writeln!(session.child.stdin.as_mut().unwrap(), "{}", refresh(i)).unwrap();
            } else {
                session = Some(Session::start(&env, &document));
            }
            let mut response = session.as_ref().unwrap().next();
            prop_assert_eq!(response.pop(), Some(0xff));
            let frame = String::from_utf8(response).unwrap();
            let (html, _) = frame.rsplit_once('\0').unwrap();
            let want = if layer == 2 { 1 } else { level };
            prop_assert!(html.contains(&format!("<h{want} ")), "{}", html);
            let shortcut = if key == 26 {
                "undefined".to_owned()
            } else {
                format!("Ctrl+{}", char::from(b'A' + key))
            };
            prop_assert!(html.contains(&format!(">{shortcut}</kbd>")), "{}", html);
        }
        prop_assert!(session.unwrap().stop().success());
    }
}
