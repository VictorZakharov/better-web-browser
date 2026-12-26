//! Pictures of peer-to-peer connections on their way through the contained media process. A
//! thread waits for it, so that script never does.

use super::*;
use crate::engine::script::network::peer_connections::{
    PeerVideoJob, PeerVideoOutcome, PeerVideoResult, PeerVideoWork,
};
use crate::media_process::{LiveVideoAnswer, MediaClient};
use crate::media_protocol::LiveVideoWork;
use std::collections::HashSet;

pub(super) struct PeerVideoPump {
    jobs: mpsc::Sender<PeerVideoJob>,
    results: mpsc::Receiver<PeerVideoResult>,
}

impl PeerVideoPump {
    fn new(client: Arc<Mutex<MediaClient>>) -> std::io::Result<Self> {
        let (jobs, incoming) = mpsc::channel();
        let (finished, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("breeze-peer-video".into())
            .spawn(move || run(&client, &incoming, &finished))?;
        Ok(Self { jobs, results })
    }
}

/// Runs until the document is gone, and then ends its streams.
fn run(
    client: &Mutex<MediaClient>,
    jobs: &mpsc::Receiver<PeerVideoJob>,
    finished: &mpsc::Sender<PeerVideoResult>,
) {
    let mut open = HashSet::new();
    let mut usable = true;
    while let Ok(job) = jobs.recv() {
        let stream = job.stream;
        if job.work == PeerVideoWork::Close {
            if usable && open.remove(&stream) {
                usable = close(client, stream);
            }
            continue;
        }
        open.insert(stream);
        let _ = finished.send(work(client, job, &mut usable));
    }
    for stream in open {
        usable = usable && close(client, stream);
    }
}

fn close(client: &Mutex<MediaClient>, stream: u64) -> bool {
    let client = client.lock();
    client.is_ok_and(|mut client| client.close_live_video(stream).is_ok())
}

fn work(client: &Mutex<MediaClient>, job: PeerVideoJob, usable: &mut bool) -> PeerVideoResult {
    let mut result = failed(&job);
    let (work, bytes) = match job.work {
        PeerVideoWork::Decode(unit) => (LiveVideoWork::Decode, unit),
        PeerVideoWork::Encode {
            width,
            height,
            bits_per_second,
            key_frame,
            nv12,
        } => {
            let work = LiveVideoWork::Encode {
                width,
                height,
                bits_per_second,
                key_frame,
            };
            (work, nv12)
        }
        PeerVideoWork::Close => return result,
    };
    if !*usable {
        return result;
    }
    let answer = match client.lock() {
        Ok(mut client) => client.live_video(job.stream, job.timestamp_100ns, work, &bytes),
        Err(_) => Err("the media client is poisoned".into()),
    };
    *usable = answer.is_ok();
    result.outcome = peer_outcome(answer);
    result
}

fn peer_outcome(answer: Result<Result<LiveVideoAnswer, String>, String>) -> PeerVideoOutcome {
    match answer {
        Ok(Ok(LiveVideoAnswer::Nothing)) => PeerVideoOutcome::Nothing,
        Ok(Ok(LiveVideoAnswer::Encoded(data))) => PeerVideoOutcome::Encoded(data),
        Ok(Ok(LiveVideoAnswer::Picture {
            width,
            height,
            nv12,
        })) => PeerVideoOutcome::Picture {
            width,
            height,
            nv12,
        },
        Ok(Err(_)) | Err(_) => PeerVideoOutcome::Failed,
    }
}

fn failed(job: &PeerVideoJob) -> PeerVideoResult {
    PeerVideoResult {
        end: job.end,
        encoder: matches!(job.work, PeerVideoWork::Encode { .. }),
        timestamp_100ns: job.timestamp_100ns,
        outcome: PeerVideoOutcome::Failed,
    }
}

impl ChildConnection {
    /// Returns what is over already, because there is no media process.
    pub(in crate::renderer_process::child) fn start_peer_video(
        &mut self,
        jobs: Vec<PeerVideoJob>,
    ) -> Vec<PeerVideoResult> {
        let pump = self.media.as_mut().and_then(|media| {
            if media.peer_video.is_none() && !jobs.is_empty() {
                media.peer_video = PeerVideoPump::new(Arc::clone(&media.client)).ok();
            }
            media.peer_video.as_ref()
        });
        jobs.into_iter()
            .filter_map(|job| {
                let job = match pump {
                    Some(pump) => pump.jobs.send(job).err()?.0,
                    None => job,
                };
                (job.work != PeerVideoWork::Close).then(|| failed(&job))
            })
            .collect()
    }

    pub(in crate::renderer_process::child) fn finished_peer_video(&self) -> Vec<PeerVideoResult> {
        let media = self.media.as_ref();
        media
            .and_then(|media| media.peer_video.as_ref())
            .map(|pump| pump.results.try_iter().collect())
            .unwrap_or_default()
    }

    /// The document that had connections and streams is gone.
    pub(in crate::renderer_process::child) fn retire_streams(&mut self) {
        if let Some(media) = self.media.as_mut() {
            media.peer_video = None;
            media.stream_audio = None;
        }
    }
}
