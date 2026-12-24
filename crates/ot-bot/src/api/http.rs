//! The little of HTTP the API needs: requests that only read, answers as JSON,
//! and a stream of events that stays open.
//!
//! It answers this machine only. Besides listening on 127.0.0.1 it looks at
//! what the reader calls it: a web page somewhere else that has its own name
//! pointed at 127.0.0.1 is turned away, and only pages served from this machine
//! may read the answers in a browser.

use super::model::{Message, Model};
use super::{now_ms, VERSION};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::time::timeout;

/// Readers at the same time; more are told to come back.
const READERS: usize = 64;
/// A request is no longer than this, and is there within this time.
const REQUEST_BYTES: usize = 8 * 1024;
const REQUEST_TIME: Duration = Duration::from_secs(10);
/// A reader that takes nothing for this long is let go.
const PATIENCE: Duration = Duration::from_secs(10);
/// On a quiet stream a sign of life this often, so both sides notice a dead line.
const SIGN_OF_LIFE: Duration = Duration::from_secs(15);
/// Events in one answer, unless fewer are asked for.
const EVENTS_AT_ONCE: usize = 200;

/// What can be asked for, below the version.
const ANSWERS: [&str; 6] = ["world", "bots", "bots/{name or id}", "creatures", "events", "stream"];

pub struct Shared {
    pub model: RefCell<Model>,
    pub stream: broadcast::Sender<Message>,
    pub readers: Cell<usize>,
}

struct Request {
    path: String,
    query: Vec<(String, String)>,
    origin: Option<String>,
    last_event: Option<u64>,
    host: String,
    method: String,
}

/// Counts a reader for as long as it is there.
struct Reader(Rc<Shared>);

impl Drop for Reader {
    fn drop(&mut self) {
        self.0.readers.set(self.0.readers.get() - 1);
    }
}

pub async fn serve(mut stream: TcpStream, shared: Rc<Shared>) {
    shared.readers.set(shared.readers.get() + 1);
    let reader = Reader(Rc::clone(&shared));
    let crowded = shared.readers.get() > READERS;
    let Ok(Some(request)) = timeout(REQUEST_TIME, read(&mut stream)).await else { return };
    let origin = request.origin.clone().filter(|origin| is_this_machine(origin.split("://").nth(1).unwrap_or("")));
    let refusal = if crowded {
        Some((503, "too many readers, try again in a while"))
    } else if !is_this_machine(&request.host) {
        Some((403, "this API answers only as localhost or 127.0.0.1"))
    } else if request.method == "OPTIONS" {
        Some((204, ""))
    } else if request.method != "GET" {
        Some((405, "this API only reads: use GET"))
    } else {
        None
    };
    if let Some((status, why)) = refusal {
        let body = if why.is_empty() { String::new() } else { json!({ "error": why }).to_string() };
        let _ = timeout(PATIENCE, stream.write_all(answer(status, &body, origin.as_deref()).as_bytes())).await;
        return;
    }
    if request.path == format!("/{VERSION}/stream") {
        follow(stream, &shared, &request, origin.as_deref()).await;
    } else {
        let (status, body) = look_up(&shared.model.borrow(), &request);
        let _ =
            timeout(PATIENCE, stream.write_all(answer(status, &body.to_string(), origin.as_deref()).as_bytes())).await;
        let _ = timeout(PATIENCE, stream.shutdown()).await;
    }
    drop(reader);
}

/// Whether this is a name for this machine, with or without a port.
fn is_this_machine(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    matches!(name.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1")
}

async fn read(stream: &mut TcpStream) -> Option<Request> {
    let (mut bytes, mut chunk) = (Vec::new(), [0u8; 1024]);
    let end = loop {
        if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break end;
        }
        if bytes.len() > REQUEST_BYTES {
            return None;
        }
        match stream.read(&mut chunk).await {
            Ok(n) if n > 0 => bytes.extend_from_slice(&chunk[..n]),
            _ => return None,
        }
    };
    parse(std::str::from_utf8(&bytes[..end]).ok()?)
}

fn parse(head: &str) -> Option<Request> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?.to_string(), first.next()?);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = query.split('&').filter_map(|pair| pair.split_once('=')).map(|(k, v)| (plain(k), plain(v))).collect();
    let header = |wanted: &str| {
        lines
            .clone()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.trim().eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value.trim().to_string())
    };
    Some(Request {
        path: plain(path),
        query,
        origin: header("origin"),
        last_event: header("last-event-id").and_then(|id| id.parse().ok()),
        host: header("host").unwrap_or_default(),
        method,
    })
}

/// "Ana%20Lind" and "Ana+Lind" are "Ana Lind".
fn plain(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(bytes.len()), 0);
    while i < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|b| (*b as char).to_digit(16)).map(|d| d as u8);
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push(high * 16 + low);
                i += 2;
            }
            (b'+', _, _) => out.push(b' '),
            (byte, _, _) => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn head(status: u16, kind: &str, origin: Option<&str>) -> String {
    let words = match status {
        200 => "OK",
        204 => "No Content",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Service Unavailable",
    };
    let mut head = format!(
        "HTTP/1.1 {status} {words}\r\nContent-Type: {kind}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nVary: Origin\r\nConnection: close\r\n"
    );
    if let Some(origin) = origin {
        head += &format!("Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Headers: Last-Event-ID\r\n");
    }
    head
}

fn answer(status: u16, body: &str, origin: Option<&str>) -> String {
    format!("{}Content-Length: {}\r\n\r\n{body}", head(status, "application/json; charset=utf-8", origin), body.len())
}

fn number(request: &Request, name: &str) -> Option<u64> {
    request.query.iter().find(|(key, _)| key == name).and_then(|(_, value)| value.parse().ok())
}

fn look_up(model: &Model, request: &Request) -> (u16, Value) {
    let at = now_ms();
    let parts: Vec<&str> = request.path.split('/').filter(|part| !part.is_empty()).collect();
    let found = match parts.as_slice() {
        [] | [VERSION] => Some(json!({
            "version": VERSION,
            "at": at,
            "answers": (ANSWERS.map(|answer| format!("/{VERSION}/{answer}"))),
        })),
        [VERSION, "world"] => serde_json::to_value(&model.world).ok(),
        [VERSION, "bots"] => Some(json!({ "at": at, "bots": model.bots() })),
        [VERSION, "bots", bot] => model.one_bot(bot).map(|bot| json!({ "at": at, "bot": bot })),
        [VERSION, "creatures"] => Some(json!({ "at": at, "creatures": model.creatures() })),
        [VERSION, "events"] => {
            let limit =
                number(request, "limit").map_or(EVENTS_AT_ONCE, |n| n.min(super::model::EVENTS_KEPT as u64) as usize);
            let events = model.events(number(request, "after"), limit);
            Some(json!({ "at": at, "last": model.last_event(), "events": events }))
        }
        _ => None,
    };
    match found {
        Some(found) => (200, found),
        None => (404, json!({ "error": "there is nothing here; /v1 lists what there is" })),
    }
}

fn written(message: &Message) -> String {
    let id = message.id.map(|id| format!("id: {id}\n")).unwrap_or_default();
    format!("{id}event: {}\ndata: {}\n\n", message.event, message.data)
}

/// The live stream, for as long as the reader keeps up.
async fn follow(mut stream: TcpStream, shared: &Shared, request: &Request, origin: Option<&str>) {
    // Listening begins in the same breath as looking up what the reader missed:
    // nothing falls between the two.
    let (mut live, mut text) = {
        let model = shared.model.borrow();
        let mut text = head(200, "text/event-stream; charset=utf-8", origin) + "\r\n";
        let data = json!({ "version": VERSION, "at": now_ms(), "last": model.last_event() }).to_string();
        text += &written(&Message { event: "hello", id: None, data });
        if let Some(after) = request.last_event.or(number(request, "after")) {
            for line in model.events(Some(after), super::model::EVENTS_KEPT) {
                text += &written(&Message { event: "event", id: line["id"].as_u64(), data: line.to_string() });
            }
        }
        (shared.stream.subscribe(), text)
    };
    let mut gone = [0u8; 64];
    loop {
        if !text.is_empty() && !matches!(timeout(PATIENCE, stream.write_all(text.as_bytes())).await, Ok(Ok(()))) {
            return;
        }
        text = tokio::select! {
            message = live.recv() => match message {
                Ok(message) => written(&message),
                // Too slow for all of it: it has to look again at how things stand.
                Err(RecvError::Lagged(_)) => written(&Message { event: "reset", id: None, data: "{}".into() }),
                Err(RecvError::Closed) => return,
            },
            // Nothing more is expected from the reader; hearing nothing at all means it has left.
            read = stream.read(&mut gone) => match read {
                Ok(n) if n > 0 => String::new(),
                _ => return,
            },
            _ = tokio::time::sleep(SIGN_OF_LIFE) => ": still here\n\n".to_string(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_for_this_machine_are_answered() {
        for host in ["localhost", "localhost:7373", "127.0.0.1:80", "[::1]:7373", "LocalHost"] {
            assert!(is_this_machine(host), "{host}");
        }
        for host in ["", "example.com", "localhost.example.com", "127.0.0.1.example.com:7373", "10.0.0.4"] {
            assert!(!is_this_machine(host), "{host}");
        }
    }

    #[test]
    fn a_request_is_read_with_its_query_and_headers() {
        let head = "GET /v1/bots/Ana%20Lind?after=7&limit=3 HTTP/1.1\r\nHost: localhost:7373\r\nlast-event-id: 12";
        let request = parse(head).unwrap();
        assert_eq!((request.path.as_str(), request.last_event), ("/v1/bots/Ana Lind", Some(12)));
        assert_eq!((number(&request, "after"), number(&request, "limit")), (Some(7), Some(3)));
        assert_eq!(plain("100%"), "100%", "a stray sign is left alone");
    }
}
