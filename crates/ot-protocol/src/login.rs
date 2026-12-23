//! Login packets for protocol 8.60 against TFS: the account login on the login port and
//! the character login on the game port. Both ends are here, so a server can reuse it.

use crate::rsa::{RsaPrivateKey, RsaPublicKey, BLOCK_SIZE};
use crate::wire::{Reader, WireError, WireResult, Writer};
use crate::xtea::XteaKey;

pub const PROTOCOL_VERSION: u16 = 860;
/// "Windows": the server then uses its plain 8.60 layouts, with no OTClient extras.
pub const CLIENT_OS: u16 = 2;

pub const OP_LOGIN_SERVER: u8 = 0x01;
pub const OP_GAME_SERVER: u8 = 0x0A;
pub const OP_CHALLENGE: u8 = 0x1F;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("credentials are too long for the login packet")]
pub struct CredentialsTooLong;

fn rsa_block(
    key: &XteaKey,
    rsa: &RsaPublicKey,
    fill: impl FnOnce(&mut Writer),
) -> Result<[u8; BLOCK_SIZE], CredentialsTooLong> {
    let mut w = Writer::new();
    w.u8(0);
    for word in key {
        w.u32(*word);
    }
    fill(&mut w);
    let plain = w.into_bytes();
    if plain.len() > BLOCK_SIZE {
        return Err(CredentialsTooLong);
    }
    let mut block = [0u8; BLOCK_SIZE];
    block[..plain.len()].copy_from_slice(&plain);
    Ok(rsa.encrypt(&block))
}

/// Payload of the account login request (login port). Frame it with `frame::seal_plain`.
pub fn account_login_request(
    account: &str,
    password: &str,
    key: &XteaKey,
    rsa: &RsaPublicKey,
) -> Result<Vec<u8>, CredentialsTooLong> {
    let block = rsa_block(key, rsa, |w| {
        w.string(account).string(password);
    })?;
    let mut w = Writer::new();
    w.u8(OP_LOGIN_SERVER).u16(CLIENT_OS).u16(PROTOCOL_VERSION);
    w.u32(0).u32(0).u32(0); // dat, spr and pic signatures; the server skips them
    w.bytes(&block);
    Ok(w.into_bytes())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharacterEntry {
    pub name: String,
    pub world: String,
    pub ip: [u8; 4],
    pub port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountLoginReply {
    Refused(String),
    Characters { motd: Option<String>, characters: Vec<CharacterEntry>, premium_days: u16 },
}

/// Parses the (decrypted) reply to the account login.
pub fn parse_account_login_reply(payload: &[u8]) -> WireResult<AccountLoginReply> {
    let mut r = Reader::new(payload);
    let mut motd = None;
    while !r.is_empty() {
        let offset = r.offset();
        match r.u8()? {
            0x0A => return Ok(AccountLoginReply::Refused(r.string()?)),
            0x14 => motd = Some(r.string()?),
            0x64 => {
                let count = r.u8()?;
                let mut characters = Vec::with_capacity(count.into());
                for _ in 0..count {
                    let name = r.string()?;
                    let world = r.string()?;
                    let ip = r.bytes(4)?.try_into().unwrap();
                    let port = r.u16()?;
                    characters.push(CharacterEntry { name, world, ip, port });
                }
                let premium_days = r.u16()?;
                return Ok(AccountLoginReply::Characters { motd, characters, premium_days });
            }
            opcode => return Err(WireError::UnknownOpcode { opcode, offset }),
        }
    }
    Err(WireError::Invalid("login reply has no character list"))
}

/// The game server speaks first: a timestamp and a random byte the login must echo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Challenge {
    pub timestamp: u32,
    pub random: u8,
}

/// Body of the challenge frame after its checksum: `u16 6, u8 0x1F, u32 timestamp, u8 random`.
pub fn parse_challenge(body: &[u8]) -> WireResult<Challenge> {
    let mut r = Reader::new(body);
    let inner = r.u16()?;
    if inner != 6 || r.u8()? != OP_CHALLENGE {
        return Err(WireError::Invalid("not a game server challenge"));
    }
    Ok(Challenge { timestamp: r.u32()?, random: r.u8()? })
}

pub fn challenge_body(challenge: Challenge) -> Vec<u8> {
    let mut w = Writer::new();
    w.u16(6).u8(OP_CHALLENGE).u32(challenge.timestamp).u8(challenge.random);
    w.into_bytes()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameLogin {
    pub os: u16,
    pub version: u16,
    pub key: XteaKey,
    pub account: String,
    pub character: String,
    pub password: String,
    pub challenge: Challenge,
}

/// Payload of the character login (game port). Frame it with `frame::seal_plain`.
pub fn game_login_request(
    account: &str,
    character: &str,
    password: &str,
    key: &XteaKey,
    challenge: Challenge,
    rsa: &RsaPublicKey,
) -> Result<Vec<u8>, CredentialsTooLong> {
    let block = rsa_block(key, rsa, |w| {
        w.u8(0); // gamemaster flag
        w.string(account).string(character).string(password);
        w.u32(challenge.timestamp).u8(challenge.random);
    })?;
    let mut w = Writer::new();
    w.u8(OP_GAME_SERVER).u16(CLIENT_OS).u16(PROTOCOL_VERSION).bytes(&block);
    Ok(w.into_bytes())
}

/// Server side of `game_login_request`.
pub fn parse_game_login(payload: &[u8], rsa: &RsaPrivateKey) -> WireResult<GameLogin> {
    let mut r = Reader::new(payload);
    if r.u8()? != OP_GAME_SERVER {
        return Err(WireError::Invalid("not a game login"));
    }
    let os = r.u16()?;
    let version = r.u16()?;
    let sealed: [u8; BLOCK_SIZE] = r.bytes(BLOCK_SIZE)?.try_into().unwrap();
    if !r.is_empty() {
        return Err(WireError::Invalid("bytes after the RSA block"));
    }
    let block = rsa.decrypt(&sealed);
    let mut r = Reader::new(&block);
    if r.u8()? != 0 {
        return Err(WireError::Invalid("RSA block does not start with 0"));
    }
    let key = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
    r.u8()?; // gamemaster flag
    let account = r.string()?;
    let character = r.string()?;
    let password = r.string()?;
    let challenge = Challenge { timestamp: r.u32()?, random: r.u8()? };
    Ok(GameLogin { os, version, key, account, character, password, challenge })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rsa::test_key;

    fn keys() -> (RsaPublicKey, RsaPrivateKey) {
        (
            RsaPublicKey::from_hex(test_key::MODULUS_HEX).unwrap(),
            RsaPrivateKey::from_hex(test_key::MODULUS_HEX, test_key::PRIVATE_EXPONENT_HEX).unwrap(),
        )
    }

    #[test]
    fn game_login_round_trip() {
        let (public, private) = keys();
        let key = [1, 2, 3, 0xFFFF_FFFF];
        let challenge = Challenge { timestamp: 0x1234_5678, random: 0x9A };
        let payload = game_login_request("acc", "Some Name", "secret pw", &key, challenge, &public).unwrap();
        assert_eq!(payload.len(), 1 + 2 + 2 + BLOCK_SIZE);
        let login = parse_game_login(&payload, &private).unwrap();
        let mut longer = payload.clone();
        longer.push(0);
        assert!(parse_game_login(&longer, &private).is_err());
        assert_eq!(
            login,
            GameLogin {
                os: 2,
                version: 860,
                key,
                account: "acc".into(),
                character: "Some Name".into(),
                password: "secret pw".into(),
                challenge
            }
        );
    }

    #[test]
    fn challenge_round_trip() {
        let challenge = Challenge { timestamp: 77, random: 3 };
        assert_eq!(parse_challenge(&challenge_body(challenge)).unwrap(), challenge);
        assert!(parse_challenge(&[6, 0, 0x1E, 0, 0, 0, 0, 0]).is_err());
    }

    #[test]
    fn account_login_layout_and_replies() {
        let (public, _) = keys();
        let payload = account_login_request("acc", "pw", &[1, 2, 3, 4], &public).unwrap();
        assert_eq!(payload.len(), 1 + 2 + 2 + 12 + BLOCK_SIZE);
        let long = "x".repeat(70);
        assert_eq!(account_login_request(&long, &long, &[1, 2, 3, 4], &public), Err(CredentialsTooLong));

        let mut w = Writer::new();
        w.u8(0x14)
            .string("1\nWelcome")
            .u8(0x64)
            .u8(1)
            .string("Bob")
            .string("World")
            .bytes(&[127, 0, 0, 1])
            .u16(7172)
            .u16(0xFFFF);
        assert_eq!(
            parse_account_login_reply(w.as_slice()).unwrap(),
            AccountLoginReply::Characters {
                motd: Some("1\nWelcome".into()),
                characters: vec![CharacterEntry {
                    name: "Bob".into(),
                    world: "World".into(),
                    ip: [127, 0, 0, 1],
                    port: 7172
                }],
                premium_days: 0xFFFF,
            }
        );
        let mut w = Writer::new();
        w.u8(0x0A).string("Account name or password is not correct.");
        assert_eq!(
            parse_account_login_reply(w.as_slice()).unwrap(),
            AccountLoginReply::Refused("Account name or password is not correct.".into())
        );
    }
}
