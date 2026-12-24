//! The 8.60 wire behind the interface every version has.

use crate::frame::{self, FrameBuffer};
use crate::game::{ClientWire, Dialect, GameParser, ServerMsg};
use crate::login;
use crate::rsa::RsaPublicKey;
use crate::xtea::XteaKey;
use ot_game::{Deed, Entry, Fault, ItemLayout, Login, Reports, Sight, Wire};

/// The name a profile knows this version by.
pub const VERSION: &str = "8.60";
/// And the same version as Canary writes it.
pub const VERSION_CANARY: &str = "8.60-canary";

/// How far a player sees in 8.60. Map descriptions are read by it, so a server
/// that speaks this wire shows its players exactly this much.
pub const SIGHT: Sight = Sight { view_x: 8, view_y: 6, surface_floor: 7, deepest_floor: 15, tile_things: 10 };

/// Opcodes of the two answers a server gives instead of letting a character in.
const OP_DISCONNECT: u8 = 0x14;
const OP_WAIT_LIST: u8 = 0x16;

enum Stage {
    /// The server speaks first: a challenge to sign the login with.
    Challenge,
    /// The login is sent; the first answer says whether the character is in.
    Answer,
    In,
}

/// One connection's worth of the 8.60 wire.
pub struct V860 {
    stage: Stage,
    key: XteaKey,
    frames: FrameBuffer,
    parser: GameParser,
    dialect: Dialect,
    /// The first game message, read while getting in.
    first: Option<Vec<u8>>,
}

impl V860 {
    pub fn new() -> Self {
        Self::of(Dialect::Tfs)
    }

    /// 8.60 as this server writes it.
    pub fn of(dialect: Dialect) -> Self {
        V860 {
            stage: Stage::Challenge,
            key: [0; 4],
            frames: FrameBuffer::new(),
            parser: GameParser::of(dialect),
            dialect,
            first: None,
        }
    }

    /// Whether this is a public key an 8.60 server can have: empty for the usual one.
    pub fn knows_key(server_key: &str) -> bool {
        server_key.is_empty() || RsaPublicKey::from_hex(server_key).is_some()
    }
}

impl Default for V860 {
    fn default() -> Self {
        Self::new()
    }
}

fn fault(err: impl std::fmt::Display) -> Fault {
    Fault(err.to_string())
}

impl Wire for V860 {
    fn version(&self) -> &'static str {
        match self.dialect {
            Dialect::Tfs => VERSION,
            Dialect::Canary => VERSION_CANARY,
        }
    }

    fn received(&mut self, bytes: &[u8]) {
        self.frames.extend(bytes);
    }

    fn enter(&mut self, who: &Login) -> Result<Entry, Fault> {
        match self.stage {
            Stage::Challenge => {
                let Some(frame) = self.frames.next_frame() else { return Ok(Entry::Waiting) };
                let challenge = login::parse_challenge(frame::open_plain(&frame).map_err(fault)?).map_err(fault)?;
                let rsa = match who.server_key {
                    "" => RsaPublicKey::otserv(),
                    hex => RsaPublicKey::from_hex(hex)
                        .ok_or_else(|| Fault("the server's key is not a 1024-bit hex number".into()))?,
                };
                self.key =
                    std::array::from_fn(|i| u32::from_le_bytes(who.random[i * 4..i * 4 + 4].try_into().unwrap()));
                let request =
                    login::game_login_request(who.account, who.character, who.password, &self.key, challenge, &rsa)
                        .map_err(fault)?;
                self.stage = Stage::Answer;
                Ok(Entry::Send(frame::seal_plain(&request).map_err(fault)?))
            }
            Stage::Answer => {
                let Some(frame) = self.frames.next_frame() else { return Ok(Entry::Waiting) };
                let payload = frame::open(&frame, &self.key)
                    .map_err(|err| Fault(format!("cannot read the server's answer (wrong RSA key?): {err}")))?;
                // A refusal is one short message; anything else is the game itself.
                let refusal = matches!(payload.first(), Some(&OP_DISCONNECT) | Some(&OP_WAIT_LIST));
                let said =
                    if refusal { GameParser::new().parse(&payload, &|_| false).msgs.into_iter().next() } else { None };
                match (payload.first(), said) {
                    (Some(&OP_DISCONNECT), Some(ServerMsg::Disconnect(reason))) => Ok(Entry::Refused(reason)),
                    (Some(&OP_DISCONNECT), _) => Err(Fault("the server refused the login".into())),
                    (Some(&OP_WAIT_LIST), Some(ServerMsg::WaitList { message, retry_seconds })) => {
                        Ok(Entry::Queue { message, retry_seconds })
                    }
                    (Some(&OP_WAIT_LIST), _) => Err(Fault("the server is full".into())),
                    _ => {
                        self.first = Some(payload);
                        self.stage = Stage::In;
                        Ok(Entry::In)
                    }
                }
            }
            Stage::In => Ok(Entry::In),
        }
    }

    fn reports(&mut self, items: &dyn ItemLayout) -> Result<Option<Reports>, Fault> {
        let payload = match self.first.take() {
            Some(first) => first,
            None => match self.frames.next_frame() {
                Some(frame) => frame::open(&frame, &self.key).map_err(fault)?,
                None => return Ok(None),
            },
        };
        let parsed = self.parser.parse(&payload, items);
        // Whoever looks into it wants to know which message it was.
        let starts = &payload[..payload.len().min(24)];
        let before = parsed.before.map_or(String::new(), |op| format!(" after 0x{op:02X}"));
        let fault = parsed.error.map(|err| Fault(format!("{err}{before}; the message starts {starts:02x?}")));
        Ok(Some(Reports { reports: parsed.msgs, fault }))
    }

    fn deed(&mut self, deed: &Deed) -> Result<Vec<u8>, Fault> {
        frame::seal(&deed.encode(), &self.key).map_err(fault)
    }
}
