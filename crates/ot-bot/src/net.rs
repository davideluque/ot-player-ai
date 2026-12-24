//! One TCP connection to the game server.

use anyhow::{anyhow, Context, Result};
use ot_game::{Deed, Entry, ItemLayout, Login, Reports, Wire};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(15);
/// A healthy connection takes a small packet at once.
const SEND_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Credentials<'a> {
    pub account: &'a str,
    pub character: &'a str,
    pub password: &'a str,
}

/// Why the server would not let the character in. The text is the server's own.
#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the server refused the login: {}", self.0.replace('\n', " "))
    }
}

impl std::error::Error for Refused {}

/// The server is full and put the character in its queue.
#[derive(Debug)]
pub struct WaitList {
    pub message: String,
    /// When the server wants to be asked again; it keeps the place for a short while.
    pub retry_seconds: u8,
}

impl std::fmt::Display for WaitList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the server is full: {}", self.message.replace('\n', " "))
    }
}

impl std::error::Error for WaitList {}

pub struct Connection {
    stream: TcpStream,
    /// The version of the wire this server speaks.
    wire: Box<dyn Wire>,
}

fn random_bytes() -> Result<[u8; 32]> {
    let mut bytes = [0u8; 32];
    std::io::Read::read_exact(
        &mut std::fs::File::open("/dev/urandom").context("no source of random numbers")?,
        &mut bytes,
    )?;
    Ok(bytes)
}

impl Connection {
    /// Connects to the game port and logs the character in, in the words of
    /// `wire`. `server_key` is the server's public key, empty for the usual one.
    pub async fn login(
        address: &str,
        credentials: &Credentials<'_>,
        wire: Box<dyn Wire>,
        server_key: &str,
    ) -> Result<Self> {
        let stream = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(address))
            .await
            .map_err(|_| anyhow!("no answer from {address}"))?
            .with_context(|| format!("cannot connect to {address}"))?;
        stream.set_nodelay(true).ok();
        let mut conn = Connection { stream, wire };
        tokio::time::timeout(LOGIN_TIMEOUT, conn.handshake(credentials, server_key))
            .await
            .map_err(|_| anyhow!("the server did not answer the login"))??;
        Ok(conn)
    }

    async fn handshake(&mut self, credentials: &Credentials<'_>, server_key: &str) -> Result<()> {
        let login = Login {
            account: credentials.account,
            character: credentials.character,
            password: credentials.password,
            server_key,
            random: random_bytes()?,
        };
        loop {
            match self.wire.enter(&login)? {
                Entry::In => return Ok(()),
                Entry::Send(bytes) => self.stream.write_all(&bytes).await?,
                Entry::Refused(reason) => return Err(Refused(reason).into()),
                Entry::Queue { message, retry_seconds } => return Err(WaitList { message, retry_seconds }.into()),
                Entry::Waiting => {
                    if !self.read_more().await? {
                        return Err(anyhow!("the server closed the connection during login"));
                    }
                }
            }
        }
    }

    /// Reads what has come from the server; false when it closed the connection.
    async fn read_more(&mut self) -> Result<bool> {
        let mut buf = [0u8; 8192];
        let n = self.stream.read(&mut buf).await?;
        self.wire.received(&buf[..n]);
        Ok(n > 0)
    }

    /// What the next message from the server reported; `None` when the server
    /// closed the connection. Safe to use in `select!`: a cancelled call loses
    /// no data.
    pub async fn recv(&mut self, items: &dyn ItemLayout) -> Result<Option<Reports>> {
        loop {
            if let Some(reports) = self.wire.reports(items)? {
                return Ok(Some(reports));
            }
            if !self.read_more().await? {
                return Ok(None);
            }
        }
    }

    pub async fn send(&mut self, deed: &Deed) -> Result<()> {
        let bytes = self.wire.deed(deed)?;
        // Without a limit, a stalled connection would keep the bot from noticing
        // anything else, a request to stop included.
        tokio::time::timeout(SEND_TIMEOUT, self.stream.write_all(&bytes))
            .await
            .map_err(|_| anyhow!("the connection stalled"))??;
        Ok(())
    }
}

/// Adapts the item table to what a wire needs to know of it.
pub struct Layout<'a>(pub &'a ot_data::ItemTypes);

impl ItemLayout for Layout<'_> {
    fn has_subtype(&self, client_id: u16) -> bool {
        self.0.has_wire_subtype(client_id)
    }
}
