use super::*;
use crate::media_protocol::{GraphPcmFormat, GraphPcmHealth, GraphPcmStatus, STREAM_PCM_CONTEXT};

impl MediaClient {
    pub(crate) fn queue_graph_pcm(
        &mut self,
        document_id: u64,
        context_id: u64,
        format: GraphPcmFormat,
        pcm: Vec<u8>,
    ) -> Result<(GraphPcmStatus, GraphPcmHealth), String> {
        format
            .validate(pcm.len())
            .map_err(|error| error.to_string())?;
        let request_id = self.allocate_request()?;
        self.send(BrowserMediaMessage::QueueGraphPcm {
            request_id,
            document_id,
            context_id,
            format,
            pcm,
        })?;
        self.receive_graph_pcm_status(request_id)
    }

    pub(crate) fn close_graph_pcm(
        &mut self,
        document_id: u64,
        context_id: u64,
    ) -> Result<bool, String> {
        let request_id = self.allocate_request()?;
        self.send(BrowserMediaMessage::CloseGraphPcm {
            request_id,
            document_id,
            context_id,
        })?;
        self.receive_graph_pcm_status(request_id)
            .map(|(status, _)| status == GraphPcmStatus::Accepted)
    }

    /// Sound of streams in media elements, which has a voice of its own.
    pub(crate) fn queue_stream_pcm(
        &mut self,
        document_id: u64,
        format: GraphPcmFormat,
        pcm: Vec<u8>,
    ) -> Result<(GraphPcmStatus, GraphPcmHealth), String> {
        self.queue_graph_pcm(document_id, STREAM_PCM_CONTEXT, format, pcm)
    }

    pub(crate) fn close_stream_pcm(&mut self, document_id: u64) -> Result<bool, String> {
        self.close_graph_pcm(document_id, STREAM_PCM_CONTEXT)
    }

    fn receive_graph_pcm_status(
        &self,
        request_id: u64,
    ) -> Result<(GraphPcmStatus, GraphPcmHealth), String> {
        match self.receive("graph PCM")? {
            WorkerMediaMessage::GraphPcmStatus {
                request_id: actual,
                status,
                health,
            } if actual == request_id => Ok((status, health)),
            _ => Err("media worker returned stale graph PCM status".into()),
        }
    }
}
