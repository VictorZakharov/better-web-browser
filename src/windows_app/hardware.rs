//! Web Bluetooth, WebUSB and speech recognition. A page gets no device until the user has picked it in the browser's
//! own window, and then only a number that stands for it, for that origin and until the browser
//! closes. Every connection lives in this process and ends with the document that opened it.
//!
//! https://webbluetoothcg.github.io/web-bluetooth/ and https://wicg.github.io/webusb/

mod blocklist;
mod bluetooth;
mod chooser;
mod dispatch;
mod grants;
mod reply;
mod speech;
mod usb;

use super::tabs::TabId;
use better_web_browser::renderer_protocol::{
    BluetoothAction, DeviceErrorName, DeviceValue, DocumentId, UsbAction,
};
use grants::Grants;
use reply::Reply;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};

type Outcome = Result<DeviceValue, Failure>;

/// Why a request failed, in the words that the page gets to see.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Failure(DeviceErrorName, String);

impl Failure {
    fn new(name: DeviceErrorName, message: impl Into<String>) -> Self {
        Self(name, message.into())
    }

    fn network(message: impl Into<String>) -> Self {
        Self::new(DeviceErrorName::Network, message)
    }
}

/// One document's use of one device.
type ConnectionKey = (TabId, DocumentId, u64);

/// A request that waits for its turn at a device.
enum Job {
    /// With the services that the page may use, which can grow while it is connected.
    Bluetooth(BluetoothAction, BTreeSet<String>, Reply),
    Usb(UsbAction, Reply),
}

#[derive(Default)]
struct State {
    grants: Grants,
    /// The thread behind each connection ends, and closes its device, when its sender goes away.
    connections: HashMap<ConnectionKey, mpsc::Sender<Job>>,
    /// The open chooser, of which there is one at a time.
    chooser: Option<(TabId, chooser::Closer)>,
    /// Documents that use USB, which hear of their devices coming and going.
    usb_listeners: Vec<UsbListener>,
    speech: speech::Sessions,
}

struct UsbListener {
    tab: TabId,
    origin: String,
    reply: Reply,
}

#[derive(Clone, Default)]
pub(super) struct HardwareService(Arc<Mutex<State>>);

impl HardwareService {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whatever the tab's documents were doing with devices ends here.
    pub(super) fn retire_tab(&self, tab: TabId) {
        let mut state = self.state();
        state.connections.retain(|key, _| key.0 != tab);
        state.speech.retire_tab(tab);
        state.usb_listeners.retain(|listener| listener.tab != tab);
        // Whoever opened the chooser takes it out once its window has closed.
        if let Some((owner, closer)) = &state.chooser
            && *owner == tab
        {
            closer.close();
        }
    }
}
