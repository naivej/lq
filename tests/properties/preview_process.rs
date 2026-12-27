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
                &[COLUMNS, STREAM, ("LQ_PREVIEW_ASSET_DIR", path_arg(&dir))],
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
}
