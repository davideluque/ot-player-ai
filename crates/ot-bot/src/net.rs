//! One TCP connection to the game server.

use anyhow::{anyhow, bail, Context, Result};
use ot_protocol::frame::{self, FrameBuffer};
use ot_protocol::game::server::ServerMsg;
use ot_protocol::game::{ClientMsg, GameParser};
use ot_protocol::login::{self, Challenge};
use ot_protocol::rsa::RsaPublicKey;
use ot_protocol::xtea::XteaKey;
use ot_protocol::ItemLayout;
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
    key: XteaKey,
    frames: FrameBuffer,
    /// The first game frame, read during login and handed out by the first `recv`.
    first: Option<Vec<u8>>,
}

fn session_key() -> Result<XteaKey> {
    let mut bytes = [0u8; 16];
    std::io::Read::read_exact(
        &mut std::fs::File::open("/dev/urandom").context("no source of random numbers")?,
        &mut bytes,
    )?;
    Ok(std::array::from_fn(|i| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())))
}

impl Connection {
    /// Connects to the game port and logs the character in.
    pub async fn login(address: &str, credentials: &Credentials<'_>, rsa: &RsaPublicKey) -> Result<Self> {
        let stream = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(address))
            .await
            .map_err(|_| anyhow!("no answer from {address}"))?
            .with_context(|| format!("cannot connect to {address}"))?;
        stream.set_nodelay(true).ok();
        let mut conn = Connection { stream, key: session_key()?, frames: FrameBuffer::new(), first: None };
        tokio::time::timeout(LOGIN_TIMEOUT, conn.handshake(credentials, rsa))
            .await
            .map_err(|_| anyhow!("the server did not answer the login"))??;
        Ok(conn)
    }

    async fn handshake(&mut self, credentials: &Credentials<'_>, rsa: &RsaPublicKey) -> Result<()> {
        let frame =
            self.read_frame().await?.ok_or_else(|| anyhow!("the server closed the connection before its challenge"))?;
        let challenge: Challenge = login::parse_challenge(frame::open_plain(&frame)?)?;
        let request = login::game_login_request(
            credentials.account,
            credentials.character,
            credentials.password,
            &self.key,
            challenge,
            rsa,
        )?;
        self.stream.write_all(&frame::seal_plain(&request)?).await?;
        // The first answer tells whether we are in: a refusal is one short message.
        let frame = self.read_frame().await?.ok_or_else(|| anyhow!("the server closed the connection during login"))?;
        let payload = frame::open(&frame, &self.key).context("cannot read the server's answer (wrong RSA key?)")?;
        match payload.first() {
            Some(0x14) => {
                let parsed = GameParser::new().parse(&payload, &|_| false);
                match parsed.msgs.into_iter().next() {
                    Some(ServerMsg::Disconnect(reason)) => Err(Refused(reason).into()),
                    _ => bail!("the server refused the login"),
                }
            }
            Some(0x16) => {
                let parsed = GameParser::new().parse(&payload, &|_| false);
                match parsed.msgs.into_iter().next() {
                    Some(ServerMsg::WaitList { message, retry_seconds }) => {
                        Err(WaitList { message, retry_seconds }.into())
                    }
                    _ => bail!("the server is full"),
                }
            }
            _ => {
                self.first = Some(payload);
                Ok(())
            }
        }
    }

    async fn read_frame(&mut self) -> Result<Option<Vec<u8>>> {
        let mut buf = [0u8; 8192];
        loop {
            if let Some(frame) = self.frames.next_frame() {
                return Ok(Some(frame));
            }
            let n = self.stream.read(&mut buf).await?;
            if n == 0 {
                return Ok(None);
            }
            self.frames.extend(&buf[..n]);
        }
    }

    /// The next decrypted game payload; `None` when the server closed the connection.
    /// Safe to use in `select!`: a cancelled call loses no data.
    pub async fn recv(&mut self) -> Result<Option<Vec<u8>>> {
        if let Some(first) = self.first.take() {
            return Ok(Some(first));
        }
        match self.read_frame().await? {
            Some(frame) => Ok(Some(frame::open(&frame, &self.key)?)),
            None => Ok(None),
        }
    }

    pub async fn send(&mut self, msg: &ClientMsg) -> Result<()> {
        let frame = frame::seal(&msg.encode(), &self.key)?;
        // Without a limit, a stalled connection would keep the bot from noticing
        // anything else, a request to stop included.
        tokio::time::timeout(SEND_TIMEOUT, self.stream.write_all(&frame))
            .await
            .map_err(|_| anyhow!("the connection stalled"))??;
        Ok(())
    }
}

/// Adapts the item table to what the protocol parser needs to know.
pub struct Layout<'a>(pub &'a ot_data::ItemTypes);

impl ItemLayout for Layout<'_> {
    fn has_subtype(&self, client_id: u16) -> bool {
        self.0.has_wire_subtype(client_id)
    }
}
