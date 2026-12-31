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
    StatusText,
    /// Everybody goes somewhere safe and logs out; then the program ends.
    Stop,
    /// Everybody logs out where they are.
    StopNow,
    Reload,
    /// How many may be online: asks, or with a number, sets it.
    Online(Option<usize>),
}

impl Command {
    /// The line that asks for it.
    pub fn line(self) -> String {
        match self {
            Command::Status => "status".into(),
            Command::StatusText => "status text".into(),
            Command::Stop => "stop".into(),
            Command::StopNow => "stop now".into(),
            Command::Reload => "reload".into(),
            Command::Online(None) => "online".into(),
            Command::Online(Some(wanted)) => format!("online {wanted}"),
        }
    }

    fn parse(line: &str) -> Option<Command> {
        let mut words = line.split_whitespace();
        let command = match (words.next()?, words.next()) {
            ("status", None) => Command::Status,
            ("status", Some("text")) => Command::StatusText,
            ("stop", None) => Command::Stop,
            ("stop", Some("now")) => Command::StopNow,
            ("reload", None) => Command::Reload,
            ("online", None) => Command::Online(None),
            ("online", Some(wanted)) => Command::Online(Some(wanted.parse().ok()?)),
            _ => return None,
        };
        words.next().is_none().then_some(command)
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
    /// Held locked for as long as the program runs: the proof that it is the only one.
    _lock: std::fs::File,
}

impl Server {
    /// Claims the runtime folder: fails when another `otbot` already runs there.
    pub async fn bind(runtime: &Path) -> Result<Server> {
        std::fs::create_dir_all(runtime).with_context(|| format!("cannot create {}", runtime.display()))?;
        std::fs::set_permissions(runtime, std::fs::Permissions::from_mode(0o700)).ok();
        let path = socket_path(runtime);
        // The lock, not the socket, decides who runs here: two programs started at the
        // same moment cannot both get it, and it is gone when its holder dies.
        let lock_path = runtime.join("otbot.lock");
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .with_context(|| format!("cannot open {}", lock_path.display()))?;
        if lock.try_lock().is_err() {
            bail!("otbot is already running here (stop it with `otbot stop`)");
        }
        // With the lock held, a socket here is left over from a crash.
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).with_context(|| format!("cannot create {}", path.display()))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).ok();
        std::fs::write(pid_path(runtime), format!("{}\n", std::process::id())).context("cannot write the pid file")?;
        let (tx, requests) = mpsc::unbounded_channel();
        tokio::task::spawn_local(async move {
            loop {
                let stream = match listener.accept().await {
                    Ok((stream, _)) => stream,
                    // Out of file handles, say: wait and listen again.
                    Err(_) => {
                        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                        continue;
                    }
                };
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
        Ok(Server { requests, runtime: runtime.to_path_buf(), held: Vec::new(), _lock: lock })
    }

    pub async fn next(&mut self) -> Option<Request> {
        self.requests.recv().await
    }

    /// Keeps the connection open; it closes when the program is done stopping.
    pub fn hold_until_exit(&mut self, request: Request) {
        self.held.push(request);
    }

    /// Removes the socket and pid file and tells whoever waits for the stop how it
    /// went: a line that starts with "ok" or with "error".
    pub fn close(&mut self, outcome: &str) {
        let _ = std::fs::remove_file(socket_path(&self.runtime));
        let _ = std::fs::remove_file(pid_path(&self.runtime));
        for request in self.held.drain(..) {
            // Best effort, without waiting: the program is about to exit.
            let _ = request.stream.try_write(format!("{outcome}\n").as_bytes());
        }
    }
}

/// Sends one command to the running program and returns its answer.
/// `Ok(None)` when nothing is running.
pub async fn send(runtime: &Path, command: Command) -> Result<Option<String>> {
    use std::io::ErrorKind;
    let path = socket_path(runtime);
    let mut stream = match UnixStream::connect(&path).await {
        Ok(stream) => stream,
        // No socket, or one nobody listens on: nothing runs here.
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => return Ok(None),
        Err(e) => bail!("cannot reach otbot through {}: {e}", path.display()),
    };
    stream.write_all(format!("{}\n", command.line()).as_bytes()).await?;
    // A stop is answered when every bot is out, which can take a fight's length,
    // and before that as long as the settings may give everybody to finish.
    let patience = std::time::Duration::from_secs(match command {
        Command::Stop => 60 * crate::config::MOST_STOP_MINUTES as u64 + 200,
        Command::StopNow => 200,
        _ => 5,
    });
    let mut answer = String::new();
    tokio::time::timeout(patience, BufReader::new(stream).read_line(&mut answer))
        .await
        .map_err(|_| anyhow!("otbot did not answer"))?
        .map_err(|e| anyhow!("no answer from otbot: {e}"))?;
    if answer.trim().is_empty() {
        bail!("otbot closed the connection without an answer");
    }
    Ok(Some(answer.trim_end().to_string()))
}
