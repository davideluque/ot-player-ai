//! The senses against the simulated server: what a bot believes about the world must
//! match what the server knows, through walking, other players and a teleport.

mod common;

use ot_bot::net::{Connection, Credentials, Layout};
use ot_bot::world::{Entry, Event, World};
use ot_protocol::game::server::ServerMsg;
use ot_protocol::game::{ClientMsg, GameParser};
use ot_protocol::rsa::RsaPublicKey;
use ot_protocol::{Direction, Item, Position};
use ot_sim::{Account, Sim, SimConfig, COINS_AT, FLOOR, TELEPORT_AT, TELEPORT_TO};
use std::rc::Rc;
use std::time::Duration;

struct Client {
    conn: Connection,
    parser: GameParser,
    world: World,
    events: Vec<Event>,
    unread: u32,
}

impl Client {
    async fn login(sim: &Sim, account: &Account) -> Client {
        let rsa = RsaPublicKey::from_hex(Sim::rsa_modulus()).unwrap();
        let credentials =
            Credentials { account: &account.account, character: &account.character, password: &account.password };
        let conn = Connection::login(sim.address(), &credentials, &rsa).await.unwrap();
        let mut client = Client {
            conn,
            parser: GameParser::new(),
            world: World::new(Rc::new(Sim::item_types())),
            events: Vec::new(),
            unread: 0,
        };
        client.settle().await;
        client
    }

    /// Reads until the server has been quiet for a moment.
    async fn settle(&mut self) {
        let items = Sim::item_types();
        while let Ok(payload) = tokio::time::timeout(Duration::from_millis(150), self.conn.recv()).await {
            let payload = payload.unwrap().expect("the server keeps the connection");
            let parsed = self.parser.parse(&payload, &Layout(&items));
            self.world.begin_frame();
            for msg in parsed.msgs {
                if msg == ServerMsg::Ping {
                    self.conn.send(&ClientMsg::Ping).await.unwrap();
                }
                self.world.apply(msg, 0.0, &mut self.events);
            }
            self.world.end_frame(&mut self.events);
            self.unread += u32::from(parsed.error.is_some());
        }
    }

    async fn act(&mut self, msg: ClientMsg) {
        self.conn.send(&msg).await.unwrap();
        self.settle().await;
    }

    fn sees(&self, name: &str) -> Option<Position> {
        self.world.visible_creatures().find(|c| c.name == name).map(|c| c.pos)
    }
}

fn at(x: u16, y: u16) -> Position {
    Position::new(x, y, FLOOR)
}

#[tokio::test(flavor = "current_thread")]
async fn the_bot_sees_what_the_server_knows() {
    let accounts = [Account::new("a", "pa", "Ana", at(1000, 1001)), Account::new("b", "pb", "Ben", at(1002, 1001))];
    // Steps take no time here: this test is about what is seen, not about pace.
    let config = SimConfig { accounts: accounts.to_vec(), step_time: Duration::from_millis(5), ..SimConfig::default() };
    let sim = Sim::start(config).await;
    let mut ana = Client::login(&sim, &accounts[0]).await;

    // The map: floor is walkable, walls and unknown ground are not, the teleport only on purpose.
    assert_eq!(ana.world.pos, Some(at(1000, 1001)));
    assert_eq!(ana.world.me().map(|c| c.name.as_str()), Some("Ana"));
    assert!(ana.world.walkable(at(1001, 1001)) && !ana.world.walkable(at(1000, 1000)), "1000,1000 is a pillar");
    assert!(
        !ana.world.walkable(TELEPORT_AT) && ana.world.enterable(TELEPORT_AT),
        "{:?}",
        ana.world.tiles.get(&TELEPORT_AT)
    );
    assert!(ana.world.walkable(COINS_AT), "coins on the floor do not block");
    assert!(!ana.world.walkable(at(980, 1001)), "outside the arena there is no ground");
    assert_eq!((ana.world.stats.level, ana.world.stats.health), (8, 185));

    // Someone logs in nearby, walks around her and talks.
    let mut ben = Client::login(&sim, &accounts[1]).await;
    ana.settle().await;
    assert_eq!(ana.sees("Ben"), Some(at(1002, 1001)));
    assert!(ana.events.iter().any(|e| matches!(e, Event::CreatureAppeared { .. })));
    assert!(!ana.world.walkable(at(1002, 1001)), "a player stands there");
    for dir in [Direction::West, Direction::West] {
        ben.act(ClientMsg::Walk(dir)).await;
    }
    // The second step is refused: Ana is in the way.
    assert_eq!(ben.world.pos, Some(at(1001, 1001)));
    assert!(ben.events.contains(&Event::WalkRefused));
    ana.settle().await;
    assert_eq!(ana.sees("Ben"), Some(at(1001, 1001)));
    ben.act(ClientMsg::Say(ot_protocol::game::client::Speech::Say("hi Ana".into()))).await;
    ana.settle().await;
    assert!(ana
        .events
        .iter()
        .any(|e| matches!(e, Event::Heard { speaker, text, .. } if speaker == "Ben" && text == "hi Ana")));

    // Ben walks onto a tile with coins: he stands between the ground and the coins.
    for dir in [Direction::East, Direction::East, Direction::South] {
        ben.act(ClientMsg::Walk(dir)).await;
    }
    assert_eq!(ben.world.pos, Some(COINS_AT));
    ana.settle().await;
    let ben_id = ana.world.visible_creatures().find(|c| c.name == "Ben").unwrap().id;
    let coins = Entry::Item(Item { id: ot_sim::COINS, subtype: Some(37) });
    assert_eq!(
        ana.world.tiles[&COINS_AT],
        vec![Entry::Item(Item::new(ot_sim::GROUND)), Entry::Creature(ben_id), coins]
    );
    ben.act(ClientMsg::Walk(Direction::North)).await;
    ana.settle().await;
    assert_eq!(ana.world.tiles[&COINS_AT], vec![Entry::Item(Item::new(ot_sim::GROUND)), coins]);
    assert_eq!(ana.sees("Ben"), Some(at(1003, 1001)));

    // Ana walks a loop that ends on the teleport; at every step she is where the server has her.
    for dir in [Direction::South, Direction::South, Direction::East, Direction::East, Direction::North, Direction::West]
    {
        ana.act(ClientMsg::Walk(dir)).await;
        assert_eq!(ana.world.pos, sim.position_of("Ana"));
    }
    assert_eq!(ana.world.pos, Some(TELEPORT_TO));
    assert!(
        ana.world.walkable(at(1016, 1005)) && !ana.world.tiles.contains_key(&at(1000, 1001)),
        "she has a whole new view"
    );
    // They are out of each other's sight now, and each knows it.
    assert_eq!(ana.sees("Ben"), None);
    ben.settle().await;
    assert_eq!(ben.sees("Ana"), None);
    assert!(ben.events.iter().any(|e| matches!(e, Event::CreatureGone { .. })));

    // Ben follows through the gap in the wall and they meet again; she is recognised, not re-learned.
    ben.events.clear();
    let path = ot_bot::pathfind::find_path(ben.world.pos.unwrap(), ot_sim::GAP, 0, 4000, |p| ben.world.walkable(p))
        .expect("a way to the gap");
    for dir in path {
        ben.act(ClientMsg::Walk(dir)).await;
        assert_eq!(ben.world.pos, sim.position_of("Ben"));
    }
    assert_eq!(ben.sees("Ana"), Some(TELEPORT_TO));
    ana.settle().await;
    assert_eq!(ana.sees("Ben"), Some(ot_sim::GAP));

    for client in [&ana, &ben] {
        assert_eq!(
            (client.unread, client.world.desyncs),
            (0, 0),
            "every packet was read and matched what the client knew"
        );
    }
}
