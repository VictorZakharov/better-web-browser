//! An address on a TURN server, kept alive while the connection lasts.

use super::stun::{
    ALLOCATE, CREATE_PERMISSION, Class, DATA_INDICATION, Message, REFRESH, SEND, Writer,
};
use super::{Found, IceServer, Question};
use crate::random_bytes;
use md5::{Digest, Md5};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};
use str0m::crypto::Sha1HmacProvider;

/// Permissions last five minutes.
const PERMISSION: Duration = Duration::from_secs(4 * 60);
const MAX_PERMISSIONS: usize = 64;

#[derive(Debug)]
struct Permission {
    peer: IpAddr,
    question: Option<Question>,
    renew: Instant,
}

#[derive(Debug)]
pub(super) struct Allocation {
    user: String,
    password: String,
    /// Realm, nonce and key, once the server has asked for them.
    access: Option<(String, String, Vec<u8>)>,
    challenges: u8,
    question: Option<Question>,
    relay: Option<SocketAddr>,
    renew: Instant,
    permissions: Vec<Permission>,
    failed: bool,
}

impl Allocation {
    pub(super) fn new(now: Instant, server: &IceServer) -> Self {
        Self {
            user: server.user.clone(),
            password: server.password.clone(),
            access: None,
            challenges: 0,
            question: Some(Question::new(now, |transaction| {
                Writer::new(ALLOCATE, Class::Request, transaction)
                    .udp_transport()
                    .finish()
            })),
            relay: None,
            renew: now,
            permissions: Vec::new(),
            failed: false,
        }
    }

    pub(super) fn relay(&self) -> Option<SocketAddr> {
        self.relay
    }

    /// Returns whether the allocation is still of use.
    pub(super) fn step(
        &mut self,
        now: Instant,
        hmac: &dyn Sha1HmacProvider,
        send: &mut dyn FnMut(Vec<u8>),
    ) -> bool {
        if self.failed {
            return false;
        }
        if self.question.is_none() && now >= self.renew {
            self.ask(now, hmac);
        }
        if let Some(question) = &mut self.question {
            match question.step(now) {
                Ok(message) => message.into_iter().for_each(&mut *send),
                Err(()) => return false,
            }
        }
        let access = self.access.clone();
        for permission in &mut self.permissions {
            if permission.question.is_none() && now >= permission.renew {
                let peer = SocketAddr::new(permission.peer, 0);
                permission.question = Some(Question::new(now, |transaction| {
                    sign(
                        Writer::new(CREATE_PERMISSION, Class::Request, transaction).peer(peer),
                        &self.user,
                        access.as_ref(),
                        hmac,
                    )
                }));
            }
            match permission
                .question
                .as_mut()
                .map(|question| question.step(now))
            {
                Some(Ok(Some(message))) => send(message),
                Some(Err(())) => {
                    permission.question = None;
                    permission.renew = now + PERMISSION;
                }
                _ => {}
            }
        }
        true
    }

    pub(super) fn next_step(&self) -> Instant {
        let own = self
            .question
            .as_ref()
            .map_or(self.renew, |question| question.due);
        self.permissions
            .iter()
            .map(|permission| {
                permission
                    .question
                    .as_ref()
                    .map_or(permission.renew, |question| question.due)
            })
            .fold(own, Instant::min)
    }

    /// Allocates, or renews what there is.
    fn ask(&mut self, now: Instant, hmac: &dyn Sha1HmacProvider) {
        let renewing = self.relay.is_some();
        self.question = Some(Question::new(now, |transaction| {
            let message = if renewing {
                Writer::new(REFRESH, Class::Request, transaction)
            } else {
                Writer::new(ALLOCATE, Class::Request, transaction).udp_transport()
            };
            sign(message, &self.user, self.access.as_ref(), hmac)
        }));
    }

    /// Outer `None`: not for this allocation.
    pub(super) fn receive(
        &mut self,
        now: Instant,
        socket: SocketAddr,
        message: &Message<'_>,
    ) -> Option<Option<Found>> {
        if message.method == DATA_INDICATION && message.class == Class::Indication {
            let relay = self.relay?;
            return Some(
                message
                    .peer
                    .zip(message.data)
                    .map(|(peer, data)| Found::Data {
                        relay,
                        peer,
                        data: data.to_vec(),
                    }),
            );
        }
        let asked = |question: &Option<Question>| {
            question
                .as_ref()
                .is_some_and(|question| question.transaction == message.transaction)
        };
        if let Some(permission) = self
            .permissions
            .iter_mut()
            .find(|permission| asked(&permission.question))
        {
            permission.question = None;
            permission.renew = now + PERMISSION;
            if message.error == Some(438) {
                permission.renew = now;
                self.accept_challenge(message);
            }
            return Some(None);
        }
        if !asked(&self.question) {
            return None;
        }
        self.question = None;
        Some(self.answered(now, socket, message))
    }

    /// Takes the reply to a request to allocate or renew.
    fn answered(
        &mut self,
        now: Instant,
        socket: SocketAddr,
        message: &Message<'_>,
    ) -> Option<Found> {
        match message.class {
            Class::Success => {
                self.challenges = 0;
                let lifetime = message.lifetime.unwrap_or(600).clamp(60, 3600);
                self.renew = now + Duration::from_secs(u64::from(lifetime) / 2);
                if self.relay.is_none() {
                    self.relay = message.relayed;
                    self.failed = self.relay.is_none();
                    return self.relay.map(|relay| Found::Relayed { socket, relay });
                }
            }
            // The server wants to know who asks, or its nonce is out of date.
            _ if matches!(message.error, Some(401 | 438)) && self.challenges < 3 => {
                self.challenges += 1;
                self.accept_challenge(message);
                self.renew = now;
            }
            _ => self.failed = true,
        }
        None
    }

    fn accept_challenge(&mut self, message: &Message<'_>) {
        let (Some(realm), Some(nonce)) = (message.realm, message.nonce) else {
            self.failed = true;
            return;
        };
        let key = Md5::digest(format!("{}:{realm}:{}", self.user, self.password)).to_vec();
        self.access = Some((realm.into(), nonce.into(), key));
    }

    pub(super) fn wrap(&mut self, now: Instant, peer: SocketAddr, data: &[u8]) -> Vec<u8> {
        let known = self
            .permissions
            .iter()
            .any(|permission| permission.peer == peer.ip());
        if !known && self.permissions.len() < MAX_PERMISSIONS {
            self.permissions.push(Permission {
                peer: peer.ip(),
                question: None,
                renew: now,
            });
        }
        let transaction = random_bytes(12).try_into().expect("twelve bytes");
        Writer::new(SEND, Class::Indication, transaction)
            .peer(peer)
            .data(data)
            .finish()
    }

    pub(super) fn release(&self, hmac: &dyn Sha1HmacProvider) -> Option<Vec<u8>> {
        self.relay?;
        let transaction = random_bytes(12).try_into().expect("twelve bytes");
        let message = Writer::new(REFRESH, Class::Request, transaction).lifetime(0);
        Some(sign(message, &self.user, self.access.as_ref(), hmac))
    }
}

fn sign(
    message: Writer,
    user: &str,
    access: Option<&(String, String, Vec<u8>)>,
    hmac: &dyn Sha1HmacProvider,
) -> Vec<u8> {
    match access {
        Some((realm, nonce, key)) => message.signed(user, realm, nonce, key, hmac),
        None => message.finish(),
    }
}
