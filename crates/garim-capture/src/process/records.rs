// SPDX-License-Identifier: GPL-3.0-or-later
//! The records the host and the capture process send each other over their
//! channel: 64 bytes each, one parser for both directions (ADR-0032).
//!
//! Byte 0 is the kind, byte 1 the version (1), byte 2 the payload's
//! length, and the payload follows, little-endian, in the order its fields
//! are declared; every byte after the payload is zero. Anything else is
//! malformed. A device id travels as at most eight chunks of up to 56
//! bytes, so ids up to 448 bytes. The decoder keeps a record's partial
//! bytes in a fixed array; a record cut off by the peer's end is that end,
//! not a malformed record.

use std::num::NonZeroU32;

use garim_core::{CaptureErrorKind, FrameSize};

use crate::DeviceId;

/// The length of every record.
pub(crate) const RECORD_BYTES: usize = 64;
const VERSION: u8 = 1;
const PAYLOAD_BYTES: usize = RECORD_BYTES - 3;
/// The most bytes of a device id one chunk carries.
const CHUNK_BYTES: usize = 56;
/// The most chunks of one id: ids up to 448 bytes.
const MAX_CHUNKS: usize = 8;
const ID_BYTES: usize = CHUNK_BYTES * MAX_CHUNKS;

const KIND_START: u8 = 1;
const KIND_DEVICE_CHUNK: u8 = 2;
const KIND_OPEN: u8 = 3;
const KIND_OPENED: u8 = 4;
const KIND_FAILED: u8 = 5;
const KIND_STATE: u8 = 6;
const KIND_LOG: u8 = 7;
const KIND_FRAME_PUBLISHED: u8 = 8;

/// Bytes that are not a record a correct peer sends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Malformed;

/// What the child's camera reports of its state, for the host's reopen
/// policy.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChildState {
    /// Frames stopped arriving while the camera is open.
    DeliveringStalled,
    /// The system interrupted the camera.
    InterruptedBegan,
    /// The interruption ended.
    InterruptedEnded,
    /// The camera was disconnected.
    Disconnected,
    /// The system reported a runtime error of the camera.
    RuntimeError,
}

const STATE_CODES: [(ChildState, u8); 5] = [
    (ChildState::DeliveringStalled, 1),
    (ChildState::InterruptedBegan, 2),
    (ChildState::InterruptedEnded, 3),
    (ChildState::Disconnected, 4),
    (ChildState::RuntimeError, 5),
];

/// The failures a child reports; a code not in the table reads as
/// `Other`, so the table may grow on one side first.
const FAILURE_CODES: [(CaptureErrorKind, u8); 7] = [
    (CaptureErrorKind::Permission, 1),
    (CaptureErrorKind::NoCamera, 2),
    (CaptureErrorKind::NotFound, 3),
    (CaptureErrorKind::Busy, 4),
    (CaptureErrorKind::FormatNotOffered, 5),
    (CaptureErrorKind::Timeout, 6),
    (CaptureErrorKind::Other, 7),
];

/// Up to 56 bytes of a device id.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct DeviceChunk {
    len: u8,
    /// Zero after `len`, so two equal chunks compare equal.
    bytes: [u8; CHUNK_BYTES],
}

impl DeviceChunk {
    /// `None` above 56 bytes.
    fn new(part: &[u8]) -> Option<DeviceChunk> {
        let mut bytes = [0; CHUNK_BYTES];
        bytes.get_mut(..part.len())?.copy_from_slice(part);
        Some(DeviceChunk {
            len: u8::try_from(part.len()).ok()?,
            bytes,
        })
    }

    /// The chunk's bytes.
    pub(crate) fn bytes(&self) -> &[u8] {
        self.bytes.get(..usize::from(self.len)).unwrap_or(&[])
    }
}

/// One record. Host to child: `Start`, the id's chunks, `Open`. Child to
/// host: the rest.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Record {
    /// The start's value, which the ring's header must carry.
    Start {
        /// The value.
        value: u64,
    },
    /// Part of the device id, in order.
    DeviceChunk(DeviceChunk),
    /// Open the camera for frames of `size` at `fps`.
    Open {
        /// The frames' size.
        size: FrameSize,
        /// The rate to ask for.
        fps: NonZeroU32,
    },
    /// The camera is open and delivers frames of `size`.
    Opened {
        /// The frames' size.
        size: FrameSize,
    },
    /// The camera failed with `kind`.
    Failed {
        /// Why.
        kind: CaptureErrorKind,
    },
    /// The camera's state changed.
    State {
        /// To what.
        what: ChildState,
    },
    /// A log line: a fixed code and three numbers.
    Log {
        /// The line's code.
        code: u16,
        /// Its numbers.
        numbers: [u64; 3],
    },
    /// A frame was published, where the backend's wake is the channel.
    FramePublished,
}

/// Appends fields to a payload.
struct Payload {
    bytes: [u8; PAYLOAD_BYTES],
    len: usize,
}

impl Payload {
    fn put(mut self, field: &[u8]) -> Payload {
        if let Some(to) = self.bytes.get_mut(self.len..self.len + field.len()) {
            to.copy_from_slice(field);
            self.len += field.len();
        }
        self
    }
}

/// Takes fields from a payload; every take that runs past it, and any
/// byte left at the end, is malformed.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], Malformed> {
        let (field, rest) = self.0.split_first_chunk::<N>().ok_or(Malformed)?;
        self.0 = rest;
        Ok(*field)
    }

    fn u32(&mut self) -> Result<u32, Malformed> {
        self.take().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, Malformed> {
        self.take().map(u64::from_le_bytes)
    }

    fn size(&mut self) -> Result<FrameSize, Malformed> {
        let (width, height) = (self.u32()?, self.u32()?);
        FrameSize::new(width, height).map_err(|_| Malformed)
    }

    fn end<T>(self, value: T) -> Result<T, Malformed> {
        self.0.is_empty().then_some(value).ok_or(Malformed)
    }
}

impl Record {
    /// The record's 64 bytes.
    pub(crate) fn encode(&self) -> [u8; RECORD_BYTES] {
        let empty = Payload {
            bytes: [0; PAYLOAD_BYTES],
            len: 0,
        };
        let (kind, payload) = match self {
            Record::Start { value } => (KIND_START, empty.put(&value.to_le_bytes())),
            Record::DeviceChunk(chunk) => (KIND_DEVICE_CHUNK, empty.put(chunk.bytes())),
            Record::Open { size, fps } => (
                KIND_OPEN,
                put_size(empty, *size).put(&fps.get().to_le_bytes()),
            ),
            Record::Opened { size } => (KIND_OPENED, put_size(empty, *size)),
            Record::Failed { kind } => (KIND_FAILED, empty.put(&[failure_code(*kind)])),
            Record::State { what } => (KIND_STATE, empty.put(&[state_code(*what)])),
            Record::Log { code, numbers } => {
                let payload = numbers
                    .iter()
                    .fold(empty.put(&code.to_le_bytes()), |payload, number| {
                        payload.put(&number.to_le_bytes())
                    });
                (KIND_LOG, payload)
            }
            Record::FramePublished => (KIND_FRAME_PUBLISHED, empty),
        };
        let mut bytes = [0; RECORD_BYTES];
        let [to_kind, to_version, to_len, to_payload @ ..] = &mut bytes;
        *to_kind = kind;
        *to_version = VERSION;
        // At most 61, by construction above.
        *to_len = u8::try_from(payload.len).unwrap_or(u8::MAX);
        *to_payload = payload.bytes;
        bytes
    }

    /// Reads one record. Malformed: an unknown kind or version, a length
    /// other than the kind's, a non-zero byte after the payload, or a field
    /// no record carries (a zero size or rate, an unknown state). An
    /// unknown failure code reads as `Other`.
    pub(crate) fn parse(bytes: &[u8; RECORD_BYTES]) -> Result<Record, Malformed> {
        let [kind, version, len, payload @ ..] = bytes;
        if *version != VERSION {
            return Err(Malformed);
        }
        let (used, unused) = payload
            .split_at_checked(usize::from(*len))
            .ok_or(Malformed)?;
        if unused.iter().any(|byte| *byte != 0) {
            return Err(Malformed);
        }
        let mut fields = Fields(used);
        let record = match *kind {
            KIND_START => Record::Start {
                value: fields.u64()?,
            },
            KIND_DEVICE_CHUNK => {
                return DeviceChunk::new(used)
                    .map(Record::DeviceChunk)
                    .ok_or(Malformed);
            }
            KIND_OPEN => Record::Open {
                size: fields.size()?,
                fps: NonZeroU32::new(fields.u32()?).ok_or(Malformed)?,
            },
            KIND_OPENED => Record::Opened {
                size: fields.size()?,
            },
            KIND_FAILED => Record::Failed {
                kind: failure_of(u8::from_le_bytes(fields.take()?)),
            },
            KIND_STATE => Record::State {
                what: state_of(u8::from_le_bytes(fields.take()?)).ok_or(Malformed)?,
            },
            KIND_LOG => Record::Log {
                code: fields.take().map(u16::from_le_bytes)?,
                numbers: [fields.u64()?, fields.u64()?, fields.u64()?],
            },
            KIND_FRAME_PUBLISHED => Record::FramePublished,
            _ => return Err(Malformed),
        };
        fields.end(record)
    }
}

fn put_size(payload: Payload, size: FrameSize) -> Payload {
    payload
        .put(&size.width().to_le_bytes())
        .put(&size.height().to_le_bytes())
}

fn failure_code(kind: CaptureErrorKind) -> u8 {
    FAILURE_CODES
        .iter()
        .find(|(known, _)| *known == kind)
        .map_or(0, |(_, code)| *code)
}

fn failure_of(code: u8) -> CaptureErrorKind {
    FAILURE_CODES
        .iter()
        .find(|(_, known)| *known == code)
        .map_or(CaptureErrorKind::Other, |(kind, _)| *kind)
}

fn state_code(what: ChildState) -> u8 {
    STATE_CODES
        .iter()
        .find(|(known, _)| *known == what)
        .map_or(0, |(_, code)| *code)
}

fn state_of(code: u8) -> Option<ChildState> {
    STATE_CODES
        .iter()
        .find(|(_, known)| *known == code)
        .map(|(what, _)| *what)
}

/// The chunks that carry `id`, in order; `None` for an id longer than 448
/// bytes, which no child is started for (`open` returns `NotFound`). An
/// empty id has no chunks.
pub(crate) fn device_chunks(id: &DeviceId) -> Option<impl Iterator<Item = Record> + '_> {
    let bytes = id.0.as_bytes();
    (bytes.len() <= ID_BYTES).then(|| {
        bytes
            .chunks(CHUNK_BYTES)
            .filter_map(DeviceChunk::new)
            .map(Record::DeviceChunk)
    })
}

/// The child's assembly of a device id from its chunks, in a fixed array.
#[derive(Debug)]
pub(crate) struct DeviceBytes {
    bytes: [u8; ID_BYTES],
    len: usize,
    chunks: usize,
}

impl Default for DeviceBytes {
    fn default() -> DeviceBytes {
        DeviceBytes {
            bytes: [0; ID_BYTES],
            len: 0,
            chunks: 0,
        }
    }
}

impl DeviceBytes {
    /// Adds the next chunk; malformed past eight chunks or 448 bytes.
    pub(crate) fn push(&mut self, chunk: &DeviceChunk) -> Result<(), Malformed> {
        let part = chunk.bytes();
        let end = self.len + part.len();
        if self.chunks == MAX_CHUNKS {
            return Err(Malformed);
        }
        self.bytes
            .get_mut(self.len..end)
            .ok_or(Malformed)?
            .copy_from_slice(part);
        self.len = end;
        self.chunks += 1;
        Ok(())
    }

    /// The id; malformed when its bytes are not UTF-8.
    pub(crate) fn into_id(self) -> Result<DeviceId, Malformed> {
        let bytes = self.bytes.get(..self.len).ok_or(Malformed)?;
        std::str::from_utf8(bytes)
            .map(|id| DeviceId(id.to_owned()))
            .map_err(|_| Malformed)
    }
}

/// What one call of [`Decoder::next`] found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Decoded {
    /// A whole record.
    Record(Record),
    /// No whole record yet; the bytes taken are kept.
    Nothing,
    /// The peer's end, also when it cuts a record off.
    PeerEnded,
    /// A malformed record, or a take that reported more bytes than it was
    /// given room for.
    Malformed,
}

/// Assembles records from a byte stream, keeping a record's partial bytes
/// in a fixed array.
#[derive(Debug)]
pub(crate) struct Decoder {
    partial: [u8; RECORD_BYTES],
    len: usize,
}

impl Default for Decoder {
    fn default() -> Decoder {
        Decoder {
            partial: [0; RECORD_BYTES],
            len: 0,
        }
    }
}

impl Decoder {
    /// Takes bytes with `take` (which fills the start of the slice it is
    /// given and returns how many it wrote, `Some(0)` when none are there
    /// now and `None` at the peer's end) until a record is whole. Never
    /// takes past the record, so no bytes of the next one are held.
    pub(crate) fn next(&mut self, mut take: impl FnMut(&mut [u8]) -> Option<usize>) -> Decoded {
        while self.len < RECORD_BYTES {
            let Some(room) = self.partial.get_mut(self.len..) else {
                return Decoded::Malformed;
            };
            match take(room) {
                None => return Decoded::PeerEnded,
                Some(0) => return Decoded::Nothing,
                Some(n) if n <= room.len() => self.len += n,
                Some(_) => return Decoded::Malformed,
            }
        }
        self.len = 0;
        match Record::parse(&self.partial) {
            Ok(record) => Decoded::Record(record),
            Err(Malformed) => Decoded::Malformed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeviceId;
    use garim_core::{CaptureErrorKind, FrameSize};
    use proptest::prelude::*;
    use std::num::NonZeroU32;

    const PAYLOAD: usize = 3;

    const KINDS: [CaptureErrorKind; 7] = [
        CaptureErrorKind::Permission,
        CaptureErrorKind::NoCamera,
        CaptureErrorKind::NotFound,
        CaptureErrorKind::Busy,
        CaptureErrorKind::FormatNotOffered,
        CaptureErrorKind::Timeout,
        CaptureErrorKind::Other,
    ];

    const STATES: [ChildState; 5] = [
        ChildState::DeliveringStalled,
        ChildState::InterruptedBegan,
        ChildState::InterruptedEnded,
        ChildState::Disconnected,
        ChildState::RuntimeError,
    ];

    fn size(width: u32, height: u32) -> FrameSize {
        FrameSize::new(width, height).unwrap()
    }

    /// An id of `len` bytes, all ASCII.
    fn id_of(len: usize) -> DeviceId {
        DeviceId(
            (0..len)
                .map(|i| char::from(b'a' + (i % 26) as u8))
                .collect(),
        )
    }

    fn chunks(id: &DeviceId) -> Vec<Record> {
        device_chunks(id).unwrap().collect()
    }

    fn assemble(records: &[Record]) -> Result<DeviceId, Malformed> {
        let mut bytes = DeviceBytes::default();
        for record in records {
            let Record::DeviceChunk(chunk) = record else {
                panic!("not a chunk: {record:?}");
            };
            bytes.push(chunk)?;
        }
        bytes.into_id()
    }

    /// One of every kind of record, with values at their edges.
    fn every_kind() -> Vec<Record> {
        let mut records = vec![
            Record::Start { value: 0 },
            Record::Start { value: u64::MAX },
            Record::Open {
                size: size(1280, 720),
                fps: NonZeroU32::new(30).unwrap(),
            },
            Record::Opened {
                size: size(640, 480),
            },
            Record::Log {
                code: 0x0101,
                numbers: [1, u64::MAX, 0],
            },
            Record::FramePublished,
        ];
        records.extend(KINDS.map(|kind| Record::Failed { kind }));
        records.extend(STATES.map(|what| Record::State { what }));
        records.extend(chunks(&id_of(3)));
        records.extend(chunks(&id_of(56)));
        records
    }

    fn encoded(records: &[Record]) -> Vec<u8> {
        records.iter().flat_map(Record::encode).collect()
    }

    /// Decodes `stream`, each take handing over at most the next of
    /// `splits` bytes in turn (0: nothing there now), and the peer's end
    /// once the stream is spent. Stops at the end or a malformed record.
    fn decode(stream: &[u8], splits: &[usize]) -> Vec<Decoded> {
        let mut decoder = Decoder::default();
        let (mut at, mut turn) = (0, 0);
        let mut out = Vec::new();
        for _ in 0..100_000 {
            let decoded = decoder.next(|into| {
                if at == stream.len() {
                    return None;
                }
                let n = splits[turn % splits.len()]
                    .min(into.len())
                    .min(stream.len() - at);
                turn += 1;
                into[..n].copy_from_slice(&stream[at..at + n]);
                at += n;
                Some(n)
            });
            match decoded {
                Decoded::Nothing => {}
                Decoded::PeerEnded | Decoded::Malformed => {
                    out.push(decoded);
                    return out;
                }
                Decoded::Record(_) => out.push(decoded),
            }
        }
        panic!("the decoder made no progress");
    }

    #[test]
    fn every_kind_of_record_round_trips() {
        for record in every_kind() {
            let bytes = record.encode();
            assert_eq!(bytes.len(), RECORD_BYTES);
            assert_eq!(bytes[1], 1, "{record:?}");
            assert_eq!(Record::parse(&bytes), Ok(record));
        }
    }

    #[test]
    fn an_unknown_kind_is_malformed() {
        let mut bytes = Record::FramePublished.encode();
        for kind in [0, 0xff] {
            bytes[0] = kind;
            assert_eq!(Record::parse(&bytes), Err(Malformed), "{kind}");
        }
        assert_eq!(Record::parse(&[0; RECORD_BYTES]), Err(Malformed));
    }

    #[test]
    fn an_unknown_version_is_malformed() {
        for record in every_kind() {
            for version in [0, 2, 0xff] {
                let mut bytes = record.encode();
                bytes[1] = version;
                assert_eq!(Record::parse(&bytes), Err(Malformed), "{record:?}");
            }
        }
    }

    #[test]
    fn a_wrong_length_is_malformed() {
        let start = Record::Start { value: 7 }.encode();
        for length in [0, 7, 9, 61, 0xff] {
            let mut bytes = start;
            bytes[2] = length;
            assert_eq!(Record::parse(&bytes), Err(Malformed), "{length}");
        }
        let mut published = Record::FramePublished.encode();
        published[2] = 1;
        assert_eq!(Record::parse(&published), Err(Malformed));
        // A chunk's length is its own, up to 56.
        let mut chunk = chunks(&id_of(56))[0].encode();
        assert_eq!(chunk[2], 56);
        chunk[2] = 57;
        assert_eq!(Record::parse(&chunk), Err(Malformed));
    }

    #[test]
    fn a_non_zero_unused_byte_is_malformed() {
        let start = Record::Start { value: u64::MAX }.encode();
        for unused in [PAYLOAD + 8, RECORD_BYTES - 1] {
            let mut bytes = start;
            bytes[unused] = 1;
            assert_eq!(Record::parse(&bytes), Err(Malformed), "{unused}");
        }
        let mut chunk = chunks(&id_of(10))[0].encode();
        chunk[PAYLOAD + 10] = b'a';
        assert_eq!(Record::parse(&chunk), Err(Malformed));
        let mut published = Record::FramePublished.encode();
        published[PAYLOAD] = 1;
        assert_eq!(Record::parse(&published), Err(Malformed));
    }

    #[test]
    fn a_value_no_record_carries_is_malformed_and_an_unknown_kind_of_failure_is_other() {
        let open = Record::Open {
            size: size(1280, 720),
            fps: NonZeroU32::new(30).unwrap(),
        }
        .encode();
        // Width, height and rate are three u32 in that order; none is zero.
        for field in 0..3 {
            let mut bytes = open;
            let at = PAYLOAD + 4 * field;
            bytes[at..at + 4].fill(0);
            assert_eq!(Record::parse(&bytes), Err(Malformed), "{field}");
        }
        let mut state = Record::State {
            what: ChildState::Disconnected,
        }
        .encode();
        state[PAYLOAD] = 0xff;
        assert_eq!(Record::parse(&state), Err(Malformed));
        // The table of failures may grow on one side first: an unknown
        // code is a failure all the same.
        let mut failed = Record::Failed {
            kind: CaptureErrorKind::Busy,
        }
        .encode();
        failed[PAYLOAD] = 0xff;
        assert_eq!(
            Record::parse(&failed),
            Ok(Record::Failed {
                kind: CaptureErrorKind::Other
            })
        );
    }

    /// `ProcessNotStarted` is the host's answer to an open alone (ADR-0032):
    /// no failure a child writes reads as it.
    #[test]
    fn no_failure_code_is_process_not_started() {
        for code in 0..=u8::MAX {
            assert_ne!(
                failure_of(code),
                CaptureErrorKind::ProcessNotStarted,
                "{code}"
            );
        }
    }

    #[test]
    fn a_malformed_record_in_the_stream_is_malformed() {
        let mut stream = encoded(&[Record::Start { value: 1 }]);
        let mut bad = Record::FramePublished.encode();
        bad[1] = 2;
        stream.extend(bad);
        assert_eq!(
            decode(&stream, &[64]),
            [
                Decoded::Record(Record::Start { value: 1 }),
                Decoded::Malformed
            ]
        );
    }

    #[test]
    fn a_record_cut_off_at_the_peers_end_is_the_peers_end() {
        assert_eq!(decode(&[], &[64]), [Decoded::PeerEnded]);
        let open = Record::Open {
            size: size(1280, 720),
            fps: NonZeroU32::new(30).unwrap(),
        };
        let mut stream = encoded(&[Record::Start { value: 1 }]);
        stream.extend(&open.encode()[..30]);
        for splits in [&[64][..], &[1][..], &[30, 0, 7][..]] {
            assert_eq!(
                decode(&stream, splits),
                [
                    Decoded::Record(Record::Start { value: 1 }),
                    Decoded::PeerEnded
                ],
                "{splits:?}"
            );
        }
    }

    #[test]
    fn device_ids_of_0_56_448_and_449_bytes() {
        for (len, count) in [(0, 0), (56, 1), (448, 8)] {
            let id = id_of(len);
            let records = chunks(&id);
            assert_eq!(records.len(), count, "{len}");
            for record in &records {
                assert_eq!(Record::parse(&record.encode()), Ok(*record));
            }
            assert_eq!(assemble(&records), Ok(id), "{len}");
        }
        assert!(device_chunks(&id_of(449)).is_none());
        // A ninth chunk is more than any id the host sends.
        let mut records = chunks(&id_of(448));
        records.push(records[0]);
        assert_eq!(assemble(&records), Err(Malformed));
    }

    #[test]
    fn an_id_whose_character_spans_two_chunks_is_whole_again() {
        let id = DeviceId(format!("{}ééé", "a".repeat(55)));
        let records = chunks(&id);
        assert_eq!(records.len(), 2);
        assert_eq!(assemble(&records), Ok(id));
        // Half a character alone is not an id.
        assert_eq!(assemble(&records[..1]), Err(Malformed));
    }

    proptest! {
        /// However the transport splits the bytes, with takes that find
        /// nothing between them, the same records come out in the same
        /// order, then the peer's end.
        #[test]
        fn records_split_across_takes_decode_the_same(
            splits in proptest::collection::vec(0_usize..=70, 1..20)
                .prop_filter("some take hands over bytes", |s| s.iter().any(|&n| n > 0)),
        ) {
            let stream = encoded(&every_kind());
            let whole = decode(&stream, &[RECORD_BYTES]);
            prop_assert_eq!(whole.len(), every_kind().len() + 1);
            prop_assert_eq!(decode(&stream, &splits), whole);
        }
    }
}
