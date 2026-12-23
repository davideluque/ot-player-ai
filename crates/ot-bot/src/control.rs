//! The control socket: how `otbot stop`, `status` and `reload` reach the running
//! program. A Unix socket in the runtime folder, readable by this user only.
//! One request per connection: a command word on a line, answered with one line.

use anyhow::{anyhow, bail, Context, Result};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Status,
    Stop,
    Reload,
}

impl Command {
    pub fn word(self) -> &'static str {
        match self {
            Command::Status => "status",
            Command::Stop => "stop",
            Command::Reload => "reload",
        }
    }

    fn parse(word: &str) -> Option<Command> {
        [Command::Status, Command::Stop, Command::Reload].into_iter().find(|c| c.word() == word)
    }
}

pub fn socket_path(runtime: &Path) -> PathBuf {
    runtime.join("otbot.sock")
}

pub fn pid_path(runtime: &Path) -> PathBuf {
    runtime.join("otbot.pid")
}

pub struct Request {
    pub command: Command,
    stream: UnixStream,
}

impl Request {
    /// Answers and closes the connection.
    pub fn reply(mut self, line: String) {
        tokio::task::spawn_local(async move {
            let _ = self.stream.write_all(format!("{line}\n").as_bytes()).await;
            let _ = self.stream.shutdown().await;
        });
    }
}

pub struct Server {
    requests: mpsc::UnboundedReceiver<Request>,
    runtime: PathBuf,
    held: Vec<Request>,
}

impl Server {
    /// Claims the runtime folder: fails when another `otbot` already runs there.
    pub async fn bind(runtime: &Path) -> Result<Server> {
        std::fs::create_dir_all(runtime).with_context(|| format!("cannot create {}", runtime.display()))?;
        std::fs::set_permissions(runtime, std::fs::Permissions::from_mode(0o700)).ok();
        let path = socket_path(runtime);
        if UnixStream::connect(&path).await.is_ok() {
            bail!("otbot is already running here (stop it with `otbot stop`)");
        }
        // A socket nobody answers is left over from a crash.
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).with_context(|| format!("cannot create {}", path.display()))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).ok();
        std::fs::write(pid_path(runtime), format!("{}\n", std::process::id())).context("cannot write the pid file")?;
        let (tx, requests) = mpsc::unbounded_channel();
        tokio::task::spawn_local(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let tx = tx.clone();
                tokio::task::spawn_local(async move {
                    let mut reader = BufReader::new(stream);
                    let mut line = String::new();
                    let read =
                        tokio::time::timeout(std::time::Duration::from_secs(5), reader.read_line(&mut line)).await;
                    let mut stream = reader.into_inner();
                    match (read, Command::parse(line.trim())) {
                        (Ok(Ok(_)), Some(command)) => {
                            let _ = tx.send(Request { command, stream });
                        }
                        _ => {
                            let _ = stream.write_all(b"error: unknown command\n").await;
                        }
                    }
                });
            }
        });
        Ok(Server { requests, runtime: runtime.to_path_buf(), held: Vec::new() })
    }

    pub async fn next(&mut self) -> Option<Request> {
        self.requests.recv().await
    }

    /// Keeps the connection open; it closes when the program is done stopping.
    pub fn hold_until_exit(&mut self, request: Request) {
        self.held.push(request);
    }

    /// Removes the socket and pid file and releases whoever waits for the stop.
    pub fn close(&mut self) {
        let _ = std::fs::remove_file(socket_path(&self.runtime));
        let _ = std::fs::remove_file(pid_path(&self.runtime));
        for request in self.held.drain(..) {
            // Best effort, without waiting: the program is about to exit.
            let _ = request.stream.try_write(b"stopped\n");
        }
    }
}

/// Sends one command to the running program and returns its answer.
/// `Ok(None)` when nothing is running.
pub async fn send(runtime: &Path, command: Command) -> Result<Option<String>> {
    let Ok(mut stream) = UnixStream::connect(socket_path(runtime)).await else { return Ok(None) };
    stream.write_all(format!("{}\n", command.word()).as_bytes()).await?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).await.map_err(|e| anyhow!("no answer from otbot: {e}"))?;
    Ok(Some(answer.trim_end().to_string()))
}
