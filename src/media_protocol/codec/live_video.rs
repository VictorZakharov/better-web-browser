use super::MediaProtocolError;
use super::wire::{Cursor, boolean, vec_u16, vec_u32, vec_u64};
use crate::media_protocol::{LiveVideoChunk, LiveVideoPicture, LiveVideoWork};

pub(super) fn encode_picture(
    payload: &mut Vec<u8>,
    picture: LiveVideoPicture,
) -> Result<(), MediaProtocolError> {
    let picture = picture.validate()?;
    vec_u64(payload, picture.request_id);
    vec_u64(payload, picture.stream_id);
    vec_u64(payload, picture.timestamp_100ns);
    vec_u64(payload, picture.length);
    match picture.work {
        LiveVideoWork::Decode => payload.push(1),
        LiveVideoWork::Encode {
            width,
            height,
            bits_per_second,
            key_frame,
        } => {
            payload.push(2);
            vec_u32(payload, width);
            vec_u32(payload, height);
            vec_u32(payload, bits_per_second);
            boolean(payload, key_frame);
        }
    }
    Ok(())
}

pub(super) fn decode_picture(
    cursor: &mut Cursor<'_>,
) -> Result<LiveVideoPicture, MediaProtocolError> {
    LiveVideoPicture {
        request_id: cursor.u64()?,
        stream_id: cursor.u64()?,
        timestamp_100ns: cursor.u64()?,
        length: cursor.u64()?,
        work: match cursor.byte()? {
            1 => LiveVideoWork::Decode,
            2 => LiveVideoWork::Encode {
                width: cursor.u32()?,
                height: cursor.u32()?,
                bits_per_second: cursor.u32()?,
                key_frame: cursor.boolean()?,
            },
            _ => return Err(MediaProtocolError::InvalidPayload("live video work")),
        },
    }
    .validate()
}

pub(super) fn encode_chunk(
    payload: &mut Vec<u8>,
    chunk: LiveVideoChunk,
) -> Result<(), MediaProtocolError> {
    let chunk = chunk.validate()?;
    vec_u64(payload, chunk.request_id);
    boolean(payload, chunk.key_frame);
    boolean(payload, chunk.last);
    vec_u16(payload, chunk.bytes.len() as u16);
    payload.extend(chunk.bytes);
    Ok(())
}

pub(super) fn decode_chunk(cursor: &mut Cursor<'_>) -> Result<LiveVideoChunk, MediaProtocolError> {
    let request_id = cursor.u64()?;
    let key_frame = cursor.boolean()?;
    let last = cursor.boolean()?;
    let length = usize::from(cursor.u16()?);
    LiveVideoChunk {
        request_id,
        key_frame,
        last,
        bytes: cursor.take(length)?.to_vec(),
    }
    .validate()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_protocol::{
        BrowserMediaMessage, MediaFrameReader, MediaFrameWriter, MediaSessionId, WorkerMediaMessage,
    };

    #[test]
    fn pictures_and_chunks_round_trip_and_reject_wrong_sizes() {
        let session = MediaSessionId::new(5).unwrap();
        let picture = LiveVideoPicture {
            request_id: 3,
            stream_id: 9,
            timestamp_100ns: 77,
            length: 64 * 48 * 3 / 2,
            work: LiveVideoWork::Encode {
                width: 64,
                height: 48,
                bits_per_second: 100_000,
                key_frame: true,
            },
        };
        let mut payload = Vec::new();
        encode_picture(&mut payload, picture).unwrap();
        assert_eq!(decode_picture(&mut Cursor::new(&payload)).unwrap(), picture);
        let close = BrowserMediaMessage::CloseLiveVideo { stream_id: 9 };
        for message in [BrowserMediaMessage::LiveVideo(picture), close] {
            let mut wire = Vec::new();
            let mut writer = MediaFrameWriter::new(&mut wire, session);
            writer.send_browser(&message).unwrap();
            let read = MediaFrameReader::new(&wire[..], session).read_browser();
            assert_eq!(read.unwrap(), message);
        }
        payload[24] += 1;
        assert!(decode_picture(&mut Cursor::new(&payload)).is_err());

        let chunk = LiveVideoChunk {
            request_id: 3,
            key_frame: true,
            last: false,
            bytes: vec![1, 2, 3],
        };
        let mut payload = Vec::new();
        encode_chunk(&mut payload, chunk.clone()).unwrap();
        assert_eq!(decode_chunk(&mut Cursor::new(&payload)).unwrap(), chunk);
        let message = WorkerMediaMessage::LiveVideoChunk(chunk.clone());
        let mut wire = Vec::new();
        let mut writer = MediaFrameWriter::new(&mut wire, session);
        writer.send_worker(&message).unwrap();
        let read = MediaFrameReader::new(&wire[..], session).read_worker();
        assert_eq!(read.unwrap(), message);
        let endless = LiveVideoChunk {
            bytes: Vec::new(),
            ..chunk
        };
        assert!(encode_chunk(&mut Vec::new(), endless).is_err());
    }
}
