//! Image decoding for `createImageBitmap` and detached images, on threads of its own: a large
//! picture takes many milliseconds that the page would otherwise spend not drawing.
use super::{JsValue, MAX_ENCODED_BYTES, decode_raster};
use crate::engine::image_decode::DecodeOptions;
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Mutex, MutexGuard, PoisonError};

const MAX_THREADS: usize = 4;
/// Each may hold a decoded picture. The script decodes in place while there are more.
const MAX_WAITING: usize = 64;

/// The arguments of the `canvasDecode` operation.
pub(super) struct Request {
    bytes: Vec<u8>,
    options: DecodeOptions,
    precise: bool,
}

impl Request {
    pub(super) fn read(args: &[JsValue]) -> Option<Self> {
        let flag = |index| matches!(args.get(index), Some(JsValue::Boolean(true)));
        Some(Self {
            bytes: args.get(1)?.as_bytes()?.to_vec(),
            options: DecodeOptions {
                ignore_orientation: flag(2),
                ignore_color_profile: flag(3),
            },
            precise: flag(4),
        })
    }

    /// Width, height, RGBA bytes and the source's 16-bit words if it has them, or null.
    pub(super) fn decode(self) -> JsValue {
        let Some(image) = decode_raster(&self.bytes, self.options, self.precise) else {
            return JsValue::Null;
        };
        let words = image.rgba16.map(|words| {
            let bytes = words.into_iter().flat_map(u16::to_le_bytes);
            JsValue::Bytes(bytes.collect())
        });
        JsValue::Array(vec![
            JsValue::from(f64::from(image.width)),
            JsValue::from(f64::from(image.height)),
            JsValue::Bytes(image.rgba),
            words.unwrap_or(JsValue::Null),
        ])
    }
}

#[derive(Default)]
struct Queue {
    requests: VecDeque<(Request, SyncSender<JsValue>)>,
    threads: usize,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    requests: VecDeque::new(),
    threads: 0,
});

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn work() {
    loop {
        let mut queue = queue();
        let Some((request, reply)) = queue.requests.pop_front() else {
            queue.threads -= 1;
            return;
        };
        drop(queue);
        // A decoder that panics drops `reply`, which reads as a picture it cannot decode.
        let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| request.decode()));
        if let Ok(decoded) = decoded {
            // Nobody listens once the page has gone.
            let _ = reply.send(decoded);
        }
    }
}

/// The pictures that one agent's scripts wait for.
#[derive(Default)]
pub(in crate::engine::script) struct Decodes {
    last: u32,
    waiting: HashMap<u32, Receiver<JsValue>>,
}

impl Decodes {
    /// Returns the picture's number, or 0 if the script has to decode it itself.
    pub(in crate::engine::script) fn start(&mut self, args: &[JsValue]) -> u32 {
        let request =
            Request::read(args).filter(|request| request.bytes.len() <= MAX_ENCODED_BYTES);
        let Some(request) = request.filter(|_| self.waiting.len() < MAX_WAITING) else {
            return 0;
        };
        let (reply, decoded) = sync_channel(1);
        let mut queue = queue();
        if queue.threads < MAX_THREADS {
            let thread = std::thread::Builder::new().name("breeze-image-decode".into());
            if thread.spawn(work).is_ok() {
                queue.threads += 1;
            } else if queue.threads == 0 {
                return 0;
            }
        }
        queue.requests.push_back((request, reply));
        self.last = self.last.checked_add(1).unwrap_or(1);
        self.waiting.insert(self.last, decoded);
        self.last
    }

    /// `false` while the picture is not ready, then once what `canvasDecode` returns.
    pub(in crate::engine::script) fn take(&mut self, number: u32) -> JsValue {
        let decoded = match self.waiting.get(&number).map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => return JsValue::Boolean(false),
            Some(Ok(decoded)) => decoded,
            Some(Err(TryRecvError::Disconnected)) | None => JsValue::Null,
        };
        self.waiting.remove(&number);
        decoded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn request(bytes: Vec<u8>) -> Vec<JsValue> {
        let name = JsValue::from("canvasDecodeStart".to_owned());
        vec![name, JsValue::Bytes(bytes)]
    }

    fn finish(decodes: &mut Decodes, number: u32) -> JsValue {
        let started = Instant::now();
        loop {
            match decodes.take(number) {
                JsValue::Boolean(false) => assert!(started.elapsed() < Duration::from_secs(30)),
                decoded => return decoded,
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn pictures_arrive_under_their_own_number_and_bad_ones_as_null() {
        let mut decodes = Decodes::default();
        let mut started = Vec::new();
        for shade in 0..12u8 {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(5, 3, image::Rgba([shade, 2, 3, 255]))
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            started.push(decodes.start(&request(png.into_inner())));
        }
        let broken = decodes.start(&request(vec![1, 2, 3]));
        for (shade, number) in started.into_iter().enumerate().rev() {
            let JsValue::Array(image) = finish(&mut decodes, number) else {
                panic!("picture {shade} was not decoded");
            };
            assert_eq!(image[0].as_number(), Some(5.0));
            assert_eq!(image[1].as_number(), Some(3.0));
            assert_eq!(image[2].as_bytes().unwrap()[..4], [shade as u8, 2, 3, 255]);
        }
        assert!(matches!(finish(&mut decodes, broken), JsValue::Null));
        assert!(matches!(decodes.take(broken), JsValue::Null));
        assert!(decodes.waiting.is_empty());
    }

    #[test]
    fn unusable_requests_and_too_many_at_once_stay_with_the_script() {
        let mut decodes = Decodes::default();
        assert_eq!(decodes.start(&[JsValue::Null, JsValue::Null]), 0);
        for _ in 0..MAX_WAITING {
            assert_ne!(decodes.start(&request(vec![0; 8])), 0);
        }
        assert_eq!(decodes.start(&request(vec![0; 8])), 0);
    }
}
