//! Ends the threads and closes the handles of a renderer that has exited.
use super::*;

impl BrokerResources {
    pub(super) fn release(self) {
        drop(self.writer);
        drop(self.media);
        drop(self.job);
        drop(self.process);
        let _ = self.writer_thread.join();
        stop_reader(self.incoming, self.reader_thread);
        let _ = self.diagnostics_thread.join();
    }
}

/// Ends the thread that queues the renderer's messages. It may be waiting for room in a full
/// queue, which nobody empties any more, so the queue has to go first.
fn stop_reader<T>(incoming: mpsc::Receiver<T>, thread: JoinHandle<()>) {
    drop(incoming);
    let _ = thread.join();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_with_a_full_queue_still_ends() {
        let (sender, incoming) = mpsc::sync_channel(1);
        let thread = std::thread::spawn(move || while sender.send(()).is_ok() {});
        let (ended, end) = mpsc::channel();
        std::thread::spawn(move || {
            stop_reader(incoming, thread);
            let _ = ended.send(());
        });
        end.recv_timeout(Duration::from_secs(10))
            .expect("the browser waited for a reader that waited for the browser");
    }
}
