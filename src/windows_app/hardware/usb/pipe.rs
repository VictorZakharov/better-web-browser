//! The transfers of one endpoint, in order, on a thread of their own: a page usually keeps a read
//! waiting on one endpoint while it writes to another.

use super::super::{Failure, reply::Reply};
use better_web_browser::renderer_protocol::{
    Base64Bytes, DeviceErrorName, DeviceValue, UsbEndpointKind, UsbStatus,
};
use nusb::transfer::{
    Buffer, Bulk, BulkOrInterrupt, Completion, EndpointDirection, In, Interrupt, Out, TransferError,
};
use nusb::{Endpoint, Interface, MaybeFuture};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

/// How many transfers the device's driver holds at once.
const MAX_IN_FLIGHT: usize = 16;

pub(super) enum Transfer {
    In(usize),
    Out(Vec<u8>),
    ClearHalt,
}

type Work = (Transfer, Reply);

/// Ends its thread, and aborts what is still waiting, when it goes away.
pub(super) struct Pipe {
    work: mpsc::Sender<Work>,
    closed: Arc<AtomicBool>,
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
    }
}

impl Pipe {
    pub(super) fn open(
        interface: &Interface,
        address: u8,
        kind: UsbEndpointKind,
    ) -> Result<Self, Failure> {
        match (kind, address & 0x80 != 0) {
            (UsbEndpointKind::Bulk, true) => start::<Bulk, In>(interface, address),
            (UsbEndpointKind::Bulk, false) => start::<Bulk, Out>(interface, address),
            (UsbEndpointKind::Interrupt, true) => start::<Interrupt, In>(interface, address),
            (UsbEndpointKind::Interrupt, false) => start::<Interrupt, Out>(interface, address),
            (UsbEndpointKind::Isochronous, _) => Err(Failure::new(
                DeviceErrorName::InvalidAccess,
                "The specified endpoint is not a bulk or interrupt endpoint.",
            )),
        }
    }

    pub(super) fn submit(&self, transfer: Transfer, reply: Reply) {
        if let Err(mpsc::SendError((_, reply))) = self.work.send((transfer, reply)) {
            reply.send(Err(failed()));
        }
    }
}

fn failed() -> Failure {
    Failure::network("A transfer error has occurred.")
}

fn start<Kind, Direction>(interface: &Interface, address: u8) -> Result<Pipe, Failure>
where
    Kind: BulkOrInterrupt + 'static,
    Direction: EndpointDirection + 'static,
{
    let endpoint = interface
        .endpoint::<Kind, Direction>(address)
        .map_err(|_| failed())?;
    let (sender, work) = mpsc::channel();
    let closed = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&closed);
    std::thread::Builder::new()
        .name("breeze-usb-endpoint".into())
        .spawn(move || serve(endpoint, &work, &flag))
        .map_err(|_| failed())?;
    Ok(Pipe {
        work: sender,
        closed,
    })
}

fn serve<Kind: BulkOrInterrupt, Direction: EndpointDirection>(
    mut endpoint: Endpoint<Kind, Direction>,
    work: &mpsc::Receiver<Work>,
    closed: &AtomicBool,
) {
    let mut waiting: VecDeque<(Reply, usize)> = VecDeque::new();
    let mut clearing: Option<Reply> = None;
    loop {
        while clearing.is_none() && waiting.len() < MAX_IN_FLIGHT {
            let next = match waiting.is_empty() {
                true => work.recv().map_err(|_| TryRecvError::Disconnected),
                false => work.try_recv(),
            };
            match next {
                Ok((Transfer::In(length), reply)) => {
                    // The driver takes whole packets only.
                    let packet = endpoint.max_packet_size().max(1);
                    endpoint.submit(Buffer::new(length.next_multiple_of(packet)));
                    waiting.push_back((reply, length));
                }
                Ok((Transfer::Out(data), reply)) => {
                    waiting.push_back((reply, data.len()));
                    endpoint.submit(data.into());
                }
                Ok((Transfer::ClearHalt, reply)) => clearing = Some(reply),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return abort(endpoint, waiting),
            }
        }
        if closed.load(Ordering::Acquire) {
            return abort(endpoint, waiting);
        }
        if waiting.is_empty() {
            if let Some(reply) = clearing.take() {
                reply.send(match endpoint.clear_halt().wait() {
                    Ok(()) => Ok(DeviceValue::Done),
                    Err(_) => Err(Failure::network("Unable to clear endpoint.")),
                });
            }
            continue;
        }
        // Short enough to notice the end of the pipe, and further transfers, in good time.
        if let Some(completion) = endpoint.wait_next_complete(Duration::from_millis(10))
            && let Some((reply, length)) = waiting.pop_front()
        {
            reply.send(outcome(completion, length, endpoint.endpoint_address()));
        }
    }
}

fn abort<Kind: BulkOrInterrupt, Direction: EndpointDirection>(
    mut endpoint: Endpoint<Kind, Direction>,
    waiting: VecDeque<(Reply, usize)>,
) {
    endpoint.cancel_all();
    for (reply, _) in waiting {
        reply.send(Err(cancelled()));
    }
}

fn cancelled() -> Failure {
    Failure::new(DeviceErrorName::Abort, "The transfer was cancelled.")
}

fn outcome(completion: Completion, length: usize, address: u8) -> Result<DeviceValue, Failure> {
    let status = status(completion.status)?;
    if address & 0x80 == 0 {
        return Ok(DeviceValue::UsbOut {
            status,
            written: completion.actual_len as u32,
        });
    }
    let mut data = completion.buffer.into_vec();
    let status = match data.len() > length {
        true => UsbStatus::Babble,
        false => status,
    };
    data.truncate(length);
    Ok(DeviceValue::UsbIn {
        status,
        data: Base64Bytes(data),
    })
}

/// A device that refuses is an answer; anything else is a failure.
pub(super) fn status(result: Result<(), TransferError>) -> Result<UsbStatus, Failure> {
    match result {
        Ok(()) => Ok(UsbStatus::Ok),
        Err(TransferError::Stall) => Ok(UsbStatus::Stall),
        Err(TransferError::Cancelled) => Err(cancelled()),
        Err(TransferError::Disconnected) => Err(Failure::new(
            DeviceErrorName::NotFound,
            "The device was disconnected.",
        )),
        Err(_) => Err(failed()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn completed(bytes: &[u8], status: Result<(), TransferError>) -> Completion {
        Completion {
            buffer: bytes.to_vec().into(),
            actual_len: bytes.len(),
            status,
        }
    }

    #[test]
    fn more_data_than_the_page_asked_for_is_babble() {
        let data = |bytes: &[u8]| Base64Bytes(bytes.to_vec());
        assert_eq!(
            outcome(completed(&[1, 2, 3], Ok(())), 3, 0x81),
            Ok(DeviceValue::UsbIn {
                status: UsbStatus::Ok,
                data: data(&[1, 2, 3])
            })
        );
        assert_eq!(
            outcome(completed(&[1, 2, 3], Ok(())), 2, 0x81),
            Ok(DeviceValue::UsbIn {
                status: UsbStatus::Babble,
                data: data(&[1, 2])
            })
        );
    }

    #[test]
    fn a_stall_is_a_status_and_a_lost_device_is_not() {
        assert_eq!(
            outcome(completed(&[], Err(TransferError::Stall)), 8, 0x02),
            Ok(DeviceValue::UsbOut {
                status: UsbStatus::Stall,
                written: 0
            })
        );
        let lost = outcome(completed(&[], Err(TransferError::Disconnected)), 8, 0x02);
        assert_eq!(lost.unwrap_err().0, DeviceErrorName::NotFound);
        let aborted = outcome(completed(&[], Err(TransferError::Cancelled)), 8, 0x81);
        assert_eq!(aborted.unwrap_err().0, DeviceErrorName::Abort);
    }
}
