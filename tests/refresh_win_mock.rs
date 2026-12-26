#![cfg(windows)]
//! Windows refresh tests with an isolated pair of named pipes.

mod common;

use common::{MutationSession, path_arg};
use lq::{RefreshMode, RefreshPreStep, refresh_pre_step};
use std::fs;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{
    ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING,
    ERROR_PIPE_NOT_CONNECTED, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND, ReadFile, WriteFile,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_NOWAIT,
};

struct TestSocket(Option<std::ffi::OsString>);

impl TestSocket {
    fn set(name: &str) -> Self {
        let previous = std::env::var_os("LYXSOCKET");
        // SAFETY: Rust supports process environment changes on Windows.
        unsafe { std::env::set_var("LYXSOCKET", name) };
        Self(previous)
    }
}

impl Drop for TestSocket {
    fn drop(&mut self) {
        // SAFETY: Rust supports process environment changes on Windows.
        unsafe {
            match &self.0 {
                Some(value) => std::env::set_var("LYXSOCKET", value),
                None => std::env::remove_var("LYXSOCKET"),
            }
        }
    }
}

fn create_pipe(name: &str, access: u32) -> io::Result<OwnedHandle> {
    let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: name is NUL-terminated and null uses the default security attributes.
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            access,
            PIPE_NOWAIT,
            1,
            4096,
            4096,
            50,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateNamedPipeW returned a new, uniquely owned handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn wait_for<T>(
    description: &str,
    mut poll: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<T> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(result) = poll()? {
            return Ok(result);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                description.to_owned(),
            ));
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn connection_status(pipe: &OwnedHandle) -> io::Result<u32> {
    // SAFETY: the owned handle is a nonblocking pipe, with no overlapped operations.
    if unsafe { ConnectNamedPipe(pipe.as_raw_handle(), null_mut()) } != 0 {
        return Ok(0);
    }
    let error = io::Error::last_os_error();
    error.raw_os_error().map(|code| code as u32).ok_or(error)
}

fn connect(pipe: &OwnedHandle) -> io::Result<()> {
    wait_for("mock client did not connect", || {
        match connection_status(pipe)? {
            ERROR_PIPE_CONNECTED => Ok(Some(())),
            0 | ERROR_PIPE_LISTENING => Ok(None),
            code => Err(io::Error::from_raw_os_error(code as i32)),
        }
    })
}

fn read_command(pipe: &OwnedHandle) -> io::Result<String> {
    let mut command = Vec::new();
    wait_for("mock client did not send a complete command", || {
        poll_command(pipe, &mut command)
    })
}

fn poll_command(pipe: &OwnedHandle, command: &mut Vec<u8>) -> io::Result<Option<String>> {
    let mut buffer = [0u8; 512];
    let mut read = 0;
    // SAFETY: the nonblocking handle and both output buffers are valid for the call.
    let ok = unsafe {
        ReadFile(
            pipe.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            &mut read,
            null_mut(),
        )
    };
    if ok == 0 {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_NO_DATA as i32) {
            Ok(None)
        } else {
            Err(error)
        };
    }
    command.extend_from_slice(&buffer[..read as usize]);
    Ok(command
        .ends_with(b"\n")
        .then(|| String::from_utf8(std::mem::take(command)).expect("mock command must be UTF-8")))
}

fn write_reply(pipe: &OwnedHandle, reply: &str) -> io::Result<()> {
    let mut written = 0;
    // SAFETY: the nonblocking handle and buffers are valid for the call.
    let ok = unsafe {
        WriteFile(
            pipe.as_raw_handle(),
            reply.as_ptr(),
            reply.len() as u32,
            &mut written,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if written as usize != reply.len() {
        return Err(io::Error::new(
            io::ErrorKind::WriteZero,
            "incomplete mock reply",
        ));
    }
    Ok(())
}

fn wait_for_client_to_close(pipe: &OwnedHandle) -> io::Result<()> {
    wait_for(
        "mock client waited for the server to close the reply pipe",
        || match connection_status(pipe)? {
            ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED => Ok(Some(())),
            ERROR_PIPE_CONNECTED => Ok(None),
            code => Err(io::Error::from_raw_os_error(code as i32)),
        },
    )?;
    // SAFETY: the owned handle remains valid after the client drops its end.
    if unsafe { DisconnectNamedPipe(pipe.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn serve(input: OwnedHandle, output: OwnedHandle) -> io::Result<Vec<String>> {
    connect(&input)?;
    let mut commands = Vec::new();
    for _ in 0..2 {
        let line = read_command(&input)?;
        let Some((client, command)) = line
            .trim_end()
            .strip_prefix("LYXCMD:")
            .and_then(|line| line.split_once(':'))
        else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected mock command {line:?}"),
            ));
        };
        let function = command.split(':').next().unwrap_or_default();
        commands.push(function.to_owned());
        connect(&output)?;
        write_reply(
            &output,
            &format!("INFO:other:{function}:\nINFO:{client}:{function}:"),
        )?;
        thread::sleep(Duration::from_millis(50));
        write_reply(&output, "\n")?;
        wait_for_client_to_close(&output)?;
    }
    Ok(commands)
}

// Keep receiving through disconnects so the test sees later retries or reloads.
fn serve_mutation(
    input: OwnedHandle,
    out_name: &str,
    done: &AtomicBool,
    mut reply: impl FnMut(&str, &str) -> String,
) -> io::Result<Vec<String>> {
    let deadline = Instant::now() + Duration::from_secs(18);
    let mut commands = Vec::new();
    let mut pending = Vec::new();
    while !done.load(Ordering::Relaxed) && Instant::now() < deadline {
        match connection_status(&input)? {
            ERROR_PIPE_CONNECTED => {
                let line = match poll_command(&input, &mut pending) {
                    Ok(Some(line)) => line,
                    Ok(None) => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(err) if err.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => continue,
                    Err(err) => return Err(err),
                };
                let (client, command) = line
                    .trim_end()
                    .strip_prefix("LYXCMD:")
                    .unwrap()
                    .split_once(':')
                    .unwrap();
                let function = command.split(':').next().unwrap();
                commands.push(command.to_owned());
                let output = create_pipe(out_name, PIPE_ACCESS_OUTBOUND)?;
                connect(&output).map_err(|error| {
                    io::Error::new(error.kind(), format!("{error} after {commands:?}"))
                })?;
                let reply = reply(client, function);
                write_reply(&output, &reply)?;
                if reply.starts_with("INFO:other:") {
                    // Give the client time to read the unmatched reply before
                    // closing the instance and letting its remaining polls run.
                    thread::sleep(Duration::from_millis(100));
                } else {
                    wait_for_client_to_close(&output)?;
                }
            }
            ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED => {
                // SAFETY: the client has disconnected and the test owns this handle.
                if unsafe { DisconnectNamedPipe(input.as_raw_handle()) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                pending.clear();
            }
            0 | ERROR_PIPE_LISTENING => thread::sleep(Duration::from_millis(5)),
            code => return Err(io::Error::from_raw_os_error(code as i32)),
        }
    }
    Ok(commands)
}

fn refresh_mutation(
    env: &MutationSession,
    doc: &std::path::Path,
    reply: impl FnMut(&str, &str) -> String + Send,
) -> (serde_json::Value, Vec<String>) {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = format!(r"LOCAL\lq_refresh_{}_{nonce}", std::process::id());
    let input = create_pipe(&format!(r"\\.\pipe\{base}.in"), PIPE_ACCESS_INBOUND).unwrap();
    let out_name = format!(r"\\.\pipe\{base}.out");
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        let server = scope.spawn(|| serve_mutation(input, &out_name, &done, reply));
        let result = env.run_env(
            &["set", path_arg(doc), "layout[Standard]", "Changed"],
            &[("LYXSOCKET", &base)],
        );
        done.store(true, Ordering::Relaxed);
        let commands = server
            .join()
            .unwrap()
            .unwrap_or_else(|error| panic!("mock exchange failed: {error}; CLI result: {result}"));
        (result, commands)
    })
}

#[test]
fn refresh_cli_aborts_before_write_when_the_windows_switch_reply_is_missing_or_failed() {
    for explicit_error in [false, true] {
        let env = MutationSession::with_config(serde_json::json!({"refresh": "save-reload"}));
        let doc = env.write_lyx(
            "mock.lyx",
            "\\begin_layout Standard\nOriginal\n\\end_layout\n",
            "",
        );
        let before = fs::read(&doc).unwrap();
        let mut switches = 0;
        let (result, commands) = refresh_mutation(&env, &doc, |client, function| match function {
            "buffer-switch" if explicit_error => {
                format!("ERROR:{client}:{function}:Command disabled\n")
            }
            "buffer-switch" if switches < 3 => {
                switches += 1;
                format!("INFO:other:{function}:\n")
            }
            _ => format!("INFO:{client}:{function}:\n"),
        });
        assert_eq!(
            result["code"], "REFRESH_PRE_ERROR",
            "{result}; {commands:?}"
        );
        assert_eq!(fs::read(&doc).unwrap(), before);
        assert!(
            !commands.is_empty(),
            "the private pipe must receive the switch"
        );
        let switch = format!("buffer-switch:{}", doc.display());
        assert!(
            commands.iter().all(|command| command == &switch),
            "{commands:?}"
        );
    }
}

#[test]
fn refresh_cli_warns_when_the_windows_save_was_sent_and_its_reply_is_missing() {
    let env = MutationSession::with_config(serde_json::json!({"refresh": "save-reload"}));
    let doc = env.write_lyx(
        "mock.lyx",
        "\\begin_layout Standard\nOriginal\n\\end_layout\n",
        "",
    );
    let (result, commands) = refresh_mutation(&env, &doc, |client, function| {
        let client = if function == "buffer-write" {
            "other"
        } else {
            client
        };
        format!("INFO:{client}:{function}:\n")
    });
    assert_eq!(result["modified_nodes"], 1, "{result}; {commands:?}");
    assert!(fs::read_to_string(&doc).unwrap().contains("Changed"));
    let warnings = common::json_warnings(&result);
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("the save command was sent")),
        "{warnings:?}"
    );
    let switch = format!("buffer-switch:{}", doc.display());
    assert_eq!(
        commands,
        [switch.as_str(), "buffer-write", &switch, "buffer-reload"]
    );
}

#[test]
fn refresh_cli_distinguishes_windows_reload_outcomes_after_writing() {
    for (at_command, reply, expected_warning) in [
        (
            "buffer-reload",
            "missing",
            Some("LyX did not confirm the reload request"),
        ),
        ("buffer-reload", "error", Some("LyX reported an error")),
        ("buffer-switch", "missing", Some("was not sent to LyX")),
        ("buffer-reload", "ok", None),
    ] {
        let env = MutationSession::with_config(serde_json::json!({"refresh": "reload"}));
        let doc = env.write_lyx(
            "mock.lyx",
            "\\begin_layout Standard\nOriginal\n\\end_layout\n",
            "",
        );
        let (result, commands) = refresh_mutation(&env, &doc, |client, function| {
            match (function == at_command, reply) {
                (true, "missing") => format!("INFO:other:{function}:\n"),
                (true, "error") => format!("ERROR:{client}:{function}:Command disabled\n"),
                _ => format!("INFO:{client}:{function}:\n"),
            }
        });
        assert_eq!(result["modified_nodes"], 1, "{result}; {commands:?}");
        assert!(fs::read_to_string(&doc).unwrap().contains("Changed"));

        let switch = format!("buffer-switch:{}", doc.display());
        if at_command == "buffer-switch" {
            assert!(
                !commands.is_empty() && commands.iter().all(|cmd| cmd == &switch),
                "{commands:?}"
            );
        } else {
            assert_eq!(commands, [switch.as_str(), "buffer-reload"]);
        }

        let warnings = common::json_warnings(&result);
        if let Some(expected) = expected_warning {
            assert_eq!(warnings.len(), 1, "{result}");
            let warning = &warnings[0];
            assert!(
                warning.contains("The file was written successfully."),
                "{warning}"
            );
            assert!(warning.contains(path_arg(&doc)), "{warning}");
            assert!(warning.contains(expected), "{warning}");
            if at_command == "buffer-reload" && reply == "missing" {
                assert!(
                    warning.contains("verify that it names this document"),
                    "{warning}"
                );
                assert!(
                    warning.contains("Choose Cancel to keep unsaved edits"),
                    "{warning}"
                );
            }
        } else {
            assert!(warnings.is_empty(), "{result}");
        }
    }
}

#[test]
fn refresh_mock_server_keeps_the_reply_pipe_open() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = format!(r"LOCAL\lq_refresh_{}_{nonce}", std::process::id());
    let input = create_pipe(&format!(r"\\.\pipe\{base}.in"), PIPE_ACCESS_INBOUND)
        .expect("create mock input pipe");
    let output = create_pipe(&format!(r"\\.\pipe\{base}.out"), PIPE_ACCESS_OUTBOUND)
        .expect("create mock output pipe");
    let server = thread::spawn(move || serve(input, output));
    let socket = TestSocket::set(&base);
    let status = refresh_pre_step("mock.lyx", RefreshMode::SaveReload);
    drop(socket);
    let commands = server
        .join()
        .expect("mock server thread")
        .expect("mock exchange");
    assert_eq!(status, RefreshPreStep::Ok);
    assert_eq!(commands, ["buffer-switch", "buffer-write"]);
}

#[path = "properties/win_refresh.rs"]
mod generated;
