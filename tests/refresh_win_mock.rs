#![cfg(windows)]
//! Windows refresh tests with an isolated pair of named pipes.

use lq::{RefreshMode, RefreshPreStep, refresh_pre_step};
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{
    ERROR_NO_DATA, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING, ERROR_PIPE_NOT_CONNECTED,
    INVALID_HANDLE_VALUE,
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
            .then(|| String::from_utf8_lossy(&command).into_owned()))
    })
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

#[test]
fn refresh_mock_server_keeps_the_reply_pipe_open() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = format!("lq_refresh_{}_{nonce}", std::process::id());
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
