//! Carries datagrams between two peers, with a clock that only moves when nothing else does.

use crate::{Certificate, Configuration, Event, Output, Peer, Request};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

pub(super) struct Side {
    pub peer: Peer,
    pub address: SocketAddr,
    pub name: Option<String>,
    pub events: Vec<Event>,
    next: Option<Instant>,
}

pub(super) fn certificate() -> Certificate {
    Certificate::generate(Duration::from_secs(1_000)).unwrap()
}

pub(super) struct Network {
    pub now: Instant,
    pub sides: [Side; 2],
    /// Datagrams are lost while this is set.
    pub cut: bool,
    pub names: Vec<(String, IpAddr)>,
}

impl Network {
    pub(super) fn new() -> Self {
        Self::configured([Configuration::default(), Configuration::default()])
    }

    pub(super) fn configured(configurations: [Configuration; 2]) -> Self {
        let now = Instant::now();
        let mut number = 0;
        let sides = configurations.map(|configuration| {
            number += 1;
            Side {
                peer: Peer::new(now, configuration, &certificate()),
                address: SocketAddr::from(([192, 168, 0, number], 5000)),
                name: None,
                events: Vec::new(),
                next: None,
            }
        });
        Self {
            now,
            sides,
            cut: false,
            names: Vec::new(),
        }
    }

    /// Offer, answer, and every candidate as the page would pass it on.
    pub(super) fn negotiate(&mut self, from: usize) {
        let to = 1 - from;
        let offer = self.sides[from].peer.create_offer(false).unwrap();
        let now = self.now;
        let kind = crate::DescriptionKind::Offer;
        self.sides[from]
            .peer
            .set_local(now, Some(kind), &offer)
            .unwrap();
        self.sides[to].peer.set_remote(now, kind, &offer).unwrap();
        let answer = self.sides[to].peer.create_answer().unwrap();
        let kind = crate::DescriptionKind::Answer;
        self.sides[to].peer.set_local(now, None, "").unwrap();
        self.sides[from]
            .peer
            .set_remote(now, kind, &answer)
            .unwrap();
    }

    /// Moves everything that waits, then lets the clock jump, until `done` or `limit`.
    pub(super) fn run(&mut self, limit: Duration, done: impl Fn(&Self) -> bool) -> bool {
        let end = self.now + limit;
        loop {
            while self.exchange() {}
            if done(self) {
                return true;
            }
            let next = self.sides.iter().filter_map(|side| side.next).min();
            let Some(next) = next.filter(|next| *next <= end) else {
                self.now = end;
                return done(self);
            };
            self.now = self.now.max(next) + Duration::from_micros(1);
            for side in &mut self.sides {
                side.peer.step(self.now);
            }
        }
    }

    fn exchange(&mut self) -> bool {
        let outputs = [0, 1].map(|index| self.sides[index].peer.take_output());
        let mut moved = false;
        for (index, output) in outputs.into_iter().enumerate() {
            let Output {
                datagrams,
                requests,
                events,
                next,
            } = output;
            self.sides[index].next = next;
            for request in requests {
                moved = true;
                self.answer(index, request);
            }
            for (_, to, data) in datagrams {
                let Some(target) = self.sides.iter().position(|side| side.address == to) else {
                    continue;
                };
                if self.cut {
                    continue;
                }
                moved = true;
                let from = self.sides[index].address;
                self.sides[target].peer.receive(self.now, to, from, &data);
            }
            for event in events {
                moved = true;
                if let Event::Candidate {
                    candidate,
                    mid,
                    index: section,
                    user,
                } = &event
                {
                    self.sides[1 - index]
                        .peer
                        .add_candidate(self.now, candidate, Some(mid), Some(*section), Some(user))
                        .unwrap();
                }
                self.sides[index].events.push(event);
            }
        }
        moved
    }

    fn answer(&mut self, index: usize, request: Request) {
        let side = &mut self.sides[index];
        match request {
            Request::OpenSockets => side
                .peer
                .sockets_opened(self.now, vec![(side.address, side.name.clone())]),
            Request::Resolve { id, host } => {
                let found: Vec<_> = self
                    .names
                    .iter()
                    .filter(|(name, _)| *name == host)
                    .map(|(_, ip)| *ip)
                    .collect();
                side.peer.resolved(self.now, id, &found);
            }
        }
    }

    pub(super) fn connected(&self) -> bool {
        self.sides
            .iter()
            .all(|side| side.peer.snapshot()["connection"] == "connected")
    }

    pub(super) fn state(&self, side: usize, name: &str) -> String {
        self.sides[side].peer.snapshot()[name]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }
}
