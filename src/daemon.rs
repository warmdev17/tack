use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::cli::SourceFilter;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum DaemonCommand {
    Toggle {
        source: SourceFilter,
        select: Option<String>,
    },
    Show {
        source: SourceFilter,
        select: Option<String>,
    },
    Hide,
    Pin {
        target: String,
    },
    RecHudShow,
    RecHudHide,
    Ping,
    Quit,
}

pub fn socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir).join("tack.sock");
    }
    std::env::temp_dir().join("tack.sock")
}

pub fn try_send(cmd: &DaemonCommand) -> bool {
    try_send_to(&socket_path(), cmd)
}

pub fn try_send_to(path: &Path, cmd: &DaemonCommand) -> bool {
    let Ok(mut stream) = UnixStream::connect(path) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));

    let Ok(mut line) = serde_json::to_string(cmd) else {
        return false;
    };
    line.push('\n');

    if stream.write_all(line.as_bytes()).is_err() || stream.flush().is_err() {
        return false;
    }

    let mut reader = BufReader::new(stream);
    let mut ack = String::new();
    reader.read_line(&mut ack).is_ok() && ack.trim() == "ok"
}

pub fn is_running() -> bool {
    try_send(&DaemonCommand::Ping)
}

pub fn bind_listener() -> Result<UnixListener> {
    bind_listener_at(&socket_path())
}

pub fn bind_listener_at(path: &Path) -> Result<UnixListener> {
    if path.exists() {
        if try_send_to(path, &DaemonCommand::Ping) {
            bail!("tack daemon is already running at {}", path.display());
        }
        let _ = fs::remove_file(path);
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    UnixListener::bind(path)
        .with_context(|| format!("failed binding tack daemon socket at {}", path.display()))
}

pub fn remove_socket() {
    let _ = fs::remove_file(socket_path());
}

pub fn read_command(mut stream: UnixStream) -> Result<(DaemonCommand, UnixStream)> {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let mut line = String::new();
    {
        let mut reader = BufReader::new(&mut stream);
        reader.read_line(&mut line)?;
    }
    let cmd: DaemonCommand =
        serde_json::from_str(line.trim()).context("failed parsing daemon command JSON")?;
    Ok((cmd, stream))
}

pub fn write_ack(mut stream: UnixStream) {
    let _ = stream.write_all(b"ok\n");
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use tempfile::tempdir;

    #[test]
    fn daemon_command_json_roundtrip_and_unix_socket_echo() {
        let dir = tempdir().unwrap();
        let sock = dir.path().join("tack.sock");
        let listener = bind_listener_at(&sock).unwrap();

        let expected = DaemonCommand::Toggle {
            source: SourceFilter::Favorites,
            select: Some("file:shot.png".to_string()),
        };

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let (cmd, stream) = read_command(stream).unwrap();
            write_ack(stream);
            cmd
        });

        assert!(try_send_to(&sock, &expected));
        assert_eq!(server.join().unwrap(), expected);

        let _ = fs::remove_file(&sock);
    }
}
