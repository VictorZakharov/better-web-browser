//! Images of a finished fetch that decode on another thread before they are installed.
//!
//! A large photograph or a filtered SVG takes tens of milliseconds, which an animating page
//! would show as a dropped frame. The request stays pending meanwhile, so it holds back the
//! load event like an unfinished fetch.
use super::*;
use crate::engine::{DecodedImage, decode_page_image, image_decodes_slowly};
use crate::renderer_protocol::FetchResponseResult;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

/// How soon the document looks again while an image is being decoded.
pub(in crate::renderer_process::child::document) const POLL_MICROS: u64 = 4_000;

pub(super) type Decoded = Result<DecodedImage, String>;

struct Decode {
    response: BrowserFetchResponse,
    result: Receiver<Decoded>,
}

#[derive(Default)]
pub(super) struct ImageDecodes(Vec<Decode>);

impl ImageDecodes {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Starts decoding the images worth a thread and returns the responses ready to install:
    /// the others, and earlier images decoded by now together with their pictures.
    pub(super) fn exchange(
        &mut self,
        responses: Vec<BrowserFetchResponse>,
        resources: &HashMap<u64, PageResource>,
    ) -> (Vec<BrowserFetchResponse>, HashMap<u64, Decoded>) {
        let mut ready = Vec::with_capacity(responses.len());
        for response in responses {
            let image = matches!(
                resources.get(&response.head.request_id),
                Some(PageResource::Image { .. })
            );
            let success = matches!(
                response.head.result,
                FetchResponseResult::Success { status, .. } if (200..300).contains(&status)
            );
            if image
                && success
                && image_decodes_slowly(&response.body)
                && let Some(result) = start(response.body.clone())
            {
                self.0.push(Decode { response, result });
            } else {
                ready.push(response);
            }
        }
        let mut decoded = HashMap::new();
        for decode in std::mem::take(&mut self.0) {
            let result = match decode.result.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.0.push(decode);
                    continue;
                }
                Err(TryRecvError::Disconnected) => Err("image decoder failed".into()),
                Ok(result) => result,
            };
            decoded.insert(decode.response.head.request_id, result);
            ready.push(decode.response);
        }
        (ready, decoded)
    }
}

fn start(bytes: Vec<u8>) -> Option<Receiver<Decoded>> {
    let (reply, result) = sync_channel(1);
    crate::engine::image_decode::background::run(move || {
        // Nobody listens once the document has gone.
        let _ = reply.send(decode_page_image(&bytes));
    })
    .then_some(result)
}

impl DocumentRuntime {
    pub(in crate::renderer_process::child::document) fn image_decode_timer(&self) -> Option<u64> {
        self.pending_resource_preloads
            .iter()
            .any(|pending| !pending.decodes.is_empty())
            .then_some(POLL_MICROS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer_protocol::{FetchResponseHead, FetchResponseType};
    use std::time::{Duration, Instant};

    fn response(request_id: u64, status: u16, body: &[u8]) -> BrowserFetchResponse {
        BrowserFetchResponse {
            head: FetchResponseHead {
                request_id,
                result: FetchResponseResult::Success {
                    response_type: FetchResponseType::Basic,
                    urls: vec!["https://example.test/a".into()],
                    status,
                    headers: Vec::new(),
                },
            },
            body: body.to_vec(),
        }
    }

    fn ids(responses: &[BrowserFetchResponse]) -> Vec<u64> {
        responses.iter().map(|item| item.head.request_id).collect()
    }

    #[test]
    fn only_slow_images_wait_and_they_arrive_with_their_picture() {
        let small = b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='2'/>".as_slice();
        let filtered = b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='2'><filter id='f'><feTurbulence/></filter></svg>".as_slice();
        let image = |name: &str| PageResource::Image { url: name.into() };
        let resources = HashMap::from([
            (1, image("small")),
            (2, image("filtered")),
            (3, image("missing")),
            (4, image("broken")),
            (5, PageResource::Stylesheet { url: "css".into() }),
        ]);
        let broken = vec![7; 5000];
        let mut decodes = ImageDecodes::default();
        let (mut ready, mut pictures) = decodes.exchange(
            vec![
                response(1, 200, small),
                response(2, 200, filtered),
                response(3, 404, &broken),
                response(4, 200, &broken),
                response(5, 200, &broken),
            ],
            &resources,
        );
        assert_eq!(ids(&ready)[..3], [1, 3, 5]);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !decodes.is_empty() {
            assert!(Instant::now() < deadline, "decoding never finished");
            std::thread::sleep(Duration::from_millis(1));
            let (more, decoded) = decodes.exchange(Vec::new(), &resources);
            ready.extend(more);
            pictures.extend(decoded);
        }
        let mut arrived = ids(&ready);
        arrived.sort_unstable();
        assert_eq!(arrived, [1, 2, 3, 4, 5]);
        assert_eq!(pictures.len(), 2);
        let picture = pictures.remove(&2).unwrap().unwrap();
        assert_eq!((picture.width, picture.height), (4, 2));
        assert!(pictures[&4].is_err());
    }
}
