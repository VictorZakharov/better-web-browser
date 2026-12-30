//! Video pixels go between a frame and the pipe directly. At 60 frames a second, every copy of a
//! 1080p picture costs a tenth of the time that it is shown.
use super::*;
use crate::renderer_protocol::video::{CHUNK_BYTES, CHUNK_HEADER_LENGTH, encode_chunk_header};
use crate::renderer_protocol::{VideoFrameChunk, VideoFrameIdentity};

pub(super) const FRAME_KIND: u16 = 0x0160;

impl<W: Write> FrameWriter<W> {
    /// Sends a complete frame in chunks, without copying its pixels.
    pub fn send_video_frame(
        &mut self,
        identity: &VideoFrameIdentity,
        bgra: &[u8],
    ) -> Result<(), ProtocolError> {
        if bgra.len() != identity.byte_length()? {
            return Err(ProtocolError::InvalidPayload("video frame size"));
        }
        for (index, bytes) in bgra.chunks(CHUNK_BYTES).enumerate() {
            let offset = (index * CHUNK_BYTES) as u32;
            let start = encode_chunk_header(identity, offset, bytes.len());
            let header = self.next_header(FRAME_KIND, start.len() + bytes.len())?;
            self.inner.write_all(&[&header[..], &start].concat())?;
            self.inner.write_all(bytes)?;
        }
        self.inner.flush()?;
        Ok(())
    }
}

impl<R: Read> FrameReader<R> {
    pub(super) fn read_video(&mut self, length: usize) -> Result<VideoFrameChunk, ProtocolError> {
        let mut header = [0_u8; CHUNK_HEADER_LENGTH];
        if length <= header.len() {
            return Err(ProtocolError::InvalidPayload("video frame chunk length"));
        }
        self.inner.read_exact(&mut header)?;
        let bytes = self.read_payload(length - CHUNK_HEADER_LENGTH)?;
        VideoFrameChunk::from_parts(&header, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer_protocol::{DocumentId, RendererSessionId, VideoFrameAssembler};

    fn identity(width: u32, height: u32) -> VideoFrameIdentity {
        VideoFrameIdentity {
            document: DocumentId::new(1).unwrap(),
            revision: 1,
            frame: 1,
            node: 1,
            width,
            height,
        }
    }

    #[test]
    fn a_frame_of_several_chunks_arrives_whole_between_other_messages() {
        let session = RendererSessionId::new(3).unwrap();
        let pixels: Vec<u8> = (0..1024 * 600 * 4)
            .map(|index| (index % 251) as u8)
            .collect();
        assert!(pixels.len() > 2 * CHUNK_BYTES);
        let mut writer = FrameWriter::new(Vec::new(), session);
        writer.send_renderer(&RendererMessage::Pong(1)).unwrap();
        writer
            .send_video_frame(&identity(1024, 600), &pixels)
            .unwrap();
        writer.send_renderer(&RendererMessage::Pong(2)).unwrap();
        assert!(
            writer
                .send_video_frame(&identity(1024, 601), &pixels)
                .is_err()
        );

        let stream = writer.into_inner();
        let mut reader = FrameReader::new(stream.as_slice(), session);
        assert_eq!(reader.read_renderer().unwrap(), RendererMessage::Pong(1));
        let mut assembler = VideoFrameAssembler::default();
        let frame = loop {
            let RendererMessage::VideoFrame(chunk) = reader.read_renderer().unwrap() else {
                panic!("expected video")
            };
            if let Some(frame) = assembler.push(chunk).unwrap() {
                break frame;
            }
        };
        assert_eq!(frame.identity, identity(1024, 600));
        assert!(*frame.pixels == *pixels);
        assert_eq!(reader.read_renderer().unwrap(), RendererMessage::Pong(2));
    }

    #[test]
    fn a_chunk_whose_lengths_disagree_is_rejected() {
        let session = RendererSessionId::new(3).unwrap();
        let mut writer = FrameWriter::new(Vec::new(), session);
        writer.send_video_frame(&identity(2, 2), &[7; 16]).unwrap();
        let mut stream = writer.into_inner();
        stream[HEADER_LENGTH + CHUNK_HEADER_LENGTH - 4] = 12;
        assert!(
            FrameReader::new(stream.as_slice(), session)
                .read_renderer()
                .is_err()
        );
    }
}
