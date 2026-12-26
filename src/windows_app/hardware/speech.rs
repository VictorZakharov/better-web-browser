//! Speech recognition by the recogniser that comes with Windows. It runs in this process, on
//! sound that pages send, and nothing of that leaves the computer.

mod engine;
mod sound;

use super::reply::Reply;
use super::{Failure, HardwareService, Outcome};
use crate::windows_app::tabs::TabId;
use better_web_browser::renderer_protocol::{
    DeviceErrorName, DeviceEvent, DeviceValue, DocumentId, RecognitionAction, RecognitionProgress,
};
use sound::Sound;
use std::collections::HashMap;
use std::sync::Arc;

/// Every session has a thread and a language model of its own.
const MAX_SESSIONS: usize = 4;

/// The sound of each session, by the document and the number that it gave the session.
#[derive(Default)]
pub(super) struct Sessions(HashMap<(TabId, DocumentId, u64), Arc<Sound>>);

impl Sessions {
    pub(super) fn retire_tab(&mut self, tab: TabId) {
        self.0.retain(|key, sound| {
            let stays = key.0 != tab;
            if !stays {
                sound.abandon();
            }
            stays
        });
    }
}

fn start(
    service: &HardwareService,
    key: (TabId, DocumentId, u64),
    reply: Reply,
    language: String,
    alternatives: u8,
) {
    let session = key.2;
    let sound = Arc::new(Sound::default());
    let sessions = &mut service.state().speech.0;
    if sessions.len() >= MAX_SESSIONS || sessions.contains_key(&key) {
        return reply.answer(Err(Failure::network("Too many pages are listening.")));
    }
    sessions.insert(key, sound.clone());
    let service = service.clone();
    spawn(reply, move |reply| {
        let tell = |progress| reply.event(DeviceEvent::Speech { session, progress });
        let started = || reply.send(Ok(DeviceValue::Done));
        let outcome = engine::listen(&sound, &language, alternatives, started, tell);
        sound.abandon();
        service.state().speech.0.remove(&key);
        match outcome {
            Ok(()) => tell(RecognitionProgress::Ended),
            Err(failure) => reply.send(Err(failure)),
        }
    });
}

pub(super) fn handle(
    service: &HardwareService,
    tab: TabId,
    reply: Reply,
    action: RecognitionAction,
) {
    let key = |session| (tab, reply.document, session);
    let find = |session| service.state().speech.0.get(&key(session)).cloned();
    match action {
        RecognitionAction::Languages => spawn(reply, |reply| {
            reply.send(engine::languages().map(DeviceValue::Languages));
        }),
        RecognitionAction::Start {
            session,
            language,
            alternatives,
        } => start(service, key(session), reply, language, alternatives),
        RecognitionAction::Audio {
            session,
            rate,
            samples,
        } => {
            // The end of a session can cross sound that is on its way.
            let taken = find(session).is_none_or(|sound| sound.add(rate, &samples.0));
            reply.answer_at_once(if taken {
                Ok(DeviceValue::Done)
            } else {
                Err(Failure::network("The recogniser cannot keep up."))
            });
        }
        RecognitionAction::Finish { session } => {
            let known = find(session).map(|sound| sound.finish()).is_some();
            reply.answer_at_once(if known {
                Ok(DeviceValue::Done)
            } else {
                Err(Failure::new(
                    DeviceErrorName::InvalidState,
                    "Nothing is being recognised.",
                ))
            });
        }
        RecognitionAction::Abort { session } => {
            if let Some(sound) = find(session) {
                sound.abandon();
            }
            reply.answer_at_once(Ok(DeviceValue::Done));
        }
    }
}

fn spawn(reply: Reply, work: impl FnOnce(Reply) + Send + 'static) {
    let refused = reply.clone();
    let spawned = std::thread::Builder::new()
        .name("breeze-speech".into())
        .spawn(move || work(reply));
    if spawned.is_err() {
        let outcome: Outcome = Err(Failure::network("The browser is out of resources"));
        refused.answer_at_once(outcome);
    }
}
