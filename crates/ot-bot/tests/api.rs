//! The API as a reader on this machine meets it, with invented bots.

use ot_bot::api::{self, fake::Fake, model::Note, view::Bot, Feed};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

fn send(address: SocketAddr, request: &str) -> TcpStream {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    stream
}

/// The whole answer, head and body.
fn ask(address: SocketAddr, method: &str, path: &str, headers: &str) -> (String, String) {
    let request = format!("{method} {path} HTTP/1.1\r\n{headers}\r\n");
    let mut answer = String::new();
    send(address, &request).read_to_string(&mut answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    (head.to_string(), body.to_string())
}

fn get(address: SocketAddr, path: &str) -> Value {
    let (head, body) = ask(address, "GET", path, "Host: localhost\r\n");
    assert!(head.starts_with("HTTP/1.1 200"), "{path}: {head}");
    serde_json::from_str(&body).unwrap()
}

/// Asks until the answer is as it should be: the notes take a moment to arrive.
fn wait_for(address: SocketAddr, path: &str, good: impl Fn(&Value) -> bool) -> Value {
    let began = Instant::now();
    loop {
        let answer = get(address, path);
        if good(&answer) {
            return answer;
        }
        assert!(began.elapsed() < Duration::from_secs(10), "{path} never came to: {answer}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn invented() -> (Fake, Feed, SocketAddr) {
    let (feed, address) = api::open(0, None).unwrap();
    let mut fake = Fake::new(feed.clone(), 3);
    fake.begin();
    (fake, feed, address)
}

#[test]
fn every_answer_is_there_and_hangs_together() {
    let (_fake, _feed, address) = invented();
    assert!(address.ip().is_loopback());
    assert_eq!(get(address, "/v1")["version"], "v1");
    let creatures = wait_for(address, "/v1/creatures", |a| a["creatures"].as_array().unwrap().len() > 4);
    let ids: Vec<&Value> = creatures["creatures"].as_array().unwrap().iter().map(|c| &c["id"]).collect();
    let bots = get(address, "/v1/bots");
    let bots = bots["bots"].as_array().unwrap();
    assert_eq!(bots.len(), 4);
    for bot in bots {
        assert!(ids.contains(&&bot["id"]), "a bot is one of the creatures");
        assert!(!bot["sees"].as_array().unwrap().contains(&bot["id"]));
        assert!(bot["sees"].as_array().unwrap().iter().all(|id| ids.contains(&id)), "{bot}");
    }
    assert_eq!(get(address, "/v1/bots/ana%20lind")["bot"], bots[0]);
    assert_eq!(get(address, &format!("/v1/bots/{}", bots[0]["id"]))["bot"], bots[0]);
    assert_eq!(get(address, "/v1/world")["places"][0]["kind"], "temple");
    let events = get(address, "/v1/events?limit=3");
    assert_eq!(events["events"].as_array().unwrap().len(), 3);
    assert_eq!(events["last"], events["events"][2]["id"]);
    assert_eq!(get(address, &format!("/v1/events?after={}", events["last"]))["events"], serde_json::json!([]));
}

#[test]
fn it_only_reads_and_only_for_this_machine() {
    let (_fake, _feed, address) = invented();
    let status = |method: &str, path: &str, headers: &str| ask(address, method, path, headers).0[9..12].to_string();
    assert_eq!(status("GET", "/v1/bots", "Host: somewhere.example\r\n"), "403");
    assert_eq!(status("GET", "/v1/bots", ""), "403");
    for method in ["POST", "PUT", "DELETE"] {
        assert_eq!(status(method, "/v1/bots/Ana%20Lind", "Host: localhost\r\n"), "405");
    }
    assert_eq!(status("GET", "/v1/bots/nobody", "Host: localhost\r\n"), "404");
    let allowed = |origin: &str| {
        let headers = format!("Host: localhost\r\nOrigin: {origin}\r\n");
        ask(address, "GET", "/v1/bots", &headers).0.contains("Access-Control-Allow-Origin")
    };
    assert!(allowed("http://localhost:5173") && allowed("http://127.0.0.1:8080"));
    assert!(!allowed("https://somewhere.example") && !allowed("http://localhost.example") && !allowed("null"));
}

#[test]
fn the_stream_tells_what_was_missed_and_then_every_step() {
    let (mut fake, _feed, address) = invented();
    wait_for(address, "/v1/events", |a| a["last"].as_u64() >= Some(8));
    let request = "GET /v1/stream HTTP/1.1\r\nHost: localhost\r\nLast-Event-ID: 6\r\n\r\n";
    let mut lines = BufReader::new(send(address, request)).lines().map(Result::unwrap);
    let mut next = || {
        let mut event = String::new();
        loop {
            let line = lines.next().unwrap();
            if let Some(name) = line.strip_prefix("event: ") {
                event = name.to_string();
            } else if let Some(data) = line.strip_prefix("data: ") {
                return (event, serde_json::from_str::<Value>(data).unwrap());
            }
        }
    };
    assert_eq!(next().0, "hello");
    assert_eq!((next().1["id"].clone(), next().1["id"].clone()), (7.into(), 8.into()));
    for _ in 0..30 {
        fake.tick();
        std::thread::sleep(Duration::from_millis(5));
    }
    let step = loop {
        let (event, data) = next();
        if event == "steps" {
            break data["steps"][0].clone();
        }
    };
    assert!(step["ms"].as_u64() > Some(0) && step["from"] != step["to"], "{step}");
}

#[test]
fn readers_that_take_nothing_cost_the_bots_nothing() {
    let (_fake, feed, address) = invented();
    let request = "GET /v1/stream HTTP/1.1\r\nHost: localhost\r\n\r\n";
    // They ask for the stream and never read a byte of it.
    let _idle: Vec<TcpStream> = (0..40).map(|_| send(address, request)).collect();
    let mut slowest = Duration::ZERO;
    for i in 0..20_000 {
        let bot = Bot { name: "Ana Lind".into(), detail: format!("{i}{}", "x".repeat(400)), ..Bot::default() };
        let began = Instant::now();
        feed.send(Note::Bot(Box::new(bot)));
        slowest = slowest.max(began.elapsed());
    }
    assert!(slowest < Duration::from_millis(100), "a note took {slowest:?}");
    // And whoever does read is still answered.
    assert_eq!(wait_for(address, "/v1", |_| true)["version"], "v1");
}

#[test]
fn what_happened_is_still_known_after_a_restart() {
    let file = std::env::temp_dir().join(format!("otbot-api-{}.jsonl", std::process::id()));
    let old = serde_json::json!({"id": 1, "at": 1, "bot": "Ana Lind", "kind": "story", "text": "waits for Bea"});
    std::fs::write(&file, format!("{old}\n")).unwrap();
    let (feed, address) = api::open(0, Some(file.clone())).unwrap();
    // The API ends with the program that feeds it, so somebody has to stay.
    let mut fake = Fake::new(feed, 3);
    fake.begin();
    let before = wait_for(address, "/v1/events", |a| a["last"].as_u64() >= Some(9));
    assert_eq!(before["events"][0], old);
    let plan = &before["events"][1];
    assert_eq!(plan["kind"], "plan");
    assert_eq!(plan["topic"], get(address, "/v1/bots/Ana%20Lind")["bot"]["doing"]["goal"]);
    assert!(plan["detail"].as_str().unwrap().starts_with("turns to: "));
    assert!(!plan["text"].as_str().unwrap().contains('_'));
    let (_feed, address) = api::open(0, Some(file.clone())).unwrap();
    let after = wait_for(address, "/v1/events", |a| a["last"].as_u64() >= Some(9));
    assert_eq!(before["events"], after["events"]);
    std::fs::remove_file(&file).unwrap();
}

/// Every field name in `value`, however deep.
fn fields(value: &Value, found: &mut std::collections::BTreeSet<String>) {
    match value {
        Value::Object(object) => {
            for (name, value) in object {
                found.insert(name.clone());
                fields(value, found);
            }
        }
        Value::Array(values) => values.iter().for_each(|value| fields(value, found)),
        _ => {}
    }
}

#[test]
fn every_field_and_every_kind_of_event_is_in_the_documentation() {
    let docs = include_str!("../../../docs/api.md");
    let (mut fake, _feed, address) = invented();
    (0..400).for_each(|_| fake.tick());
    let mut found = std::collections::BTreeSet::new();
    for path in ["/v1", "/v1/world", "/v1/bots", "/v1/bots/Ana%20Lind", "/v1/creatures", "/v1/events"] {
        fields(&get(address, path), &mut found);
    }
    let whole = Bot { sex: Some("female"), detail: "x".into(), ..Bot::default() };
    fields(&serde_json::to_value(whole).unwrap(), &mut found);
    assert!(found.len() > 60, "{found:?}");
    let missing: Vec<&String> =
        found.iter().filter(|f| !docs.contains(&format!("`{f}`")) && !docs.contains(&format!("\"{f}\""))).collect();
    assert!(missing.is_empty(), "docs/api.md does not say what these are: {missing:?}");
    // The kinds the bots' own code tells of.
    let code = include_str!("../src/bot.rs").to_string() + include_str!("../src/api/watch.rs");
    let kinds: Vec<&str> =
        code.split("Happening::new(\"").skip(1).map(|rest| rest.split('"').next().unwrap()).collect();
    assert!(kinds.len() > 5);
    for kind in kinds.into_iter().chain(["plan", "story", "loot", "gear"]) {
        assert!(docs.contains(&format!("`{kind}`")), "docs/api.md does not tell of \"{kind}\"");
    }
}
