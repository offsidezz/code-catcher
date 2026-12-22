//! Канал между окном и фоном: длина и JSON. В Windows именованный канал, в Mac и Linux сокет.
//!
//! Открыть его может только тот же пользователь: канал Windows защищает так по умолчанию, сокет лежит в закрытой папке.

use std::io::{self, Read, Write};

use serde_json::Value;

pub use system::{ask, serve};

fn send(pipe: &mut impl Write, value: &Value) -> io::Result<()> {
    let text = value.to_string();
    let mut data = (text.len() as u32).to_le_bytes().to_vec();
    data.extend(text.as_bytes());
    pipe.write_all(&data)
}

fn receive(pipe: &mut impl Read) -> io::Result<Value> {
    let mut size = [0; 4];
    pipe.read_exact(&mut size)?;
    let size = u32::from_le_bytes(size);
    if size > 4 << 20 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; size as usize];
    pipe.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}

#[cfg(windows)]
mod system {
    use std::fs::{File, OpenOptions};
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::path::Path;
    use std::time::Duration;

    use serde_json::Value;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{FlushFileBuffers, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
    use windows_sys::Win32::System::Pipes::*;

    use super::{receive, send};
    use crate::config::instance_name;
    use crate::util::wide;

    fn pipe_name(folder: &Path) -> String {
        format!("\\\\.\\pipe\\{}-rs", instance_name(folder))
    }

    /// Запрос окна к фону. None, если фон не запущен.
    pub fn ask(folder: &Path, request: Value) -> Option<Value> {
        let name = pipe_name(folder);
        for _ in 0..50 {
            match OpenOptions::new().read(true).write(true).open(&name) {
                Ok(mut pipe) => {
                    if let Ok(answer) = send(&mut pipe, &request).and_then(|_| receive(&mut pipe)) {
                        return Some(answer);
                    }
                }
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => unsafe {
                    WaitNamedPipeW(wide(&name).as_ptr(), 2000);
                },
                Err(_) => return None,
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    /// Отвечать на запросы по одному, пока жива программа.
    pub fn serve(folder: &Path, handle: impl Fn(&Value) -> Value) {
        let name = wide(&pipe_name(folder));
        let raw = unsafe {
            CreateNamedPipeW(
                name.as_ptr(), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1, 1 << 16, 1 << 16, 0, std::ptr::null(),
            )
        };
        if raw == INVALID_HANDLE_VALUE {
            return;
        }
        let mut pipe = unsafe { File::from_raw_handle(raw as _) };
        loop {
            let handle_raw = pipe.as_raw_handle() as _;
            let connected =
                unsafe { ConnectNamedPipe(handle_raw, std::ptr::null_mut()) != 0 || GetLastError() == ERROR_PIPE_CONNECTED };
            if connected {
                if let Ok(request) = receive(&mut pipe) {
                    let _ = send(&mut pipe, &handle(&request));
                    unsafe { FlushFileBuffers(handle_raw) };
                }
            } else {
                std::thread::sleep(Duration::from_millis(200));
            }
            unsafe { DisconnectNamedPipe(handle_raw) };
        }
    }
}

#[cfg(not(windows))]
mod system {
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;

    use serde_json::Value;

    use super::{receive, send};

    const NAME: &str = "agent.sock";

    /// Запрос окна к фону. None, если фон не запущен.
    pub fn ask(folder: &Path, request: Value) -> Option<Value> {
        let mut socket = UnixStream::connect(folder.join(NAME)).ok()?;
        send(&mut socket, &request).and_then(|_| receive(&mut socket)).ok()
    }

    /// Отвечать на запросы по одному, пока жива программа.
    pub fn serve(folder: &Path, handle: impl Fn(&Value) -> Value) {
        let path = folder.join(NAME);
        let _ = std::fs::remove_file(&path); // остался от прошлого запуска: замок уже наш
        let Ok(listener) = UnixListener::bind(path) else { return };
        for mut socket in listener.incoming().flatten() {
            if let Ok(request) = receive(&mut socket) {
                let _ = send(&mut socket, &handle(&request));
            }
        }
    }
}
