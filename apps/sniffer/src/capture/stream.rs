//! Turning TCP segments back into game messages.
//!
//! TCP delivers a byte stream, cut into packets however the network likes:
//! one packet can hold half a message, or three of them. So for each
//! direction of each connection we keep the bytes we've seen in order, and
//! cut messages out of them. Dofus 3 frames each message with its length as
//! a protobuf varint, then the message bytes.

use super::proto::read_varint;

/// Largest frame we accept; anything bigger means we lost track of the
/// stream (for example we started listening mid-message).
pub(crate) const MAX_FRAME: usize = 1 << 20;

/// What [`Stream::push`] did with a segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Push {
    /// Appended in order.
    InOrder,
    /// Already seen (a retransmission); dropped.
    Duplicate,
    /// Bytes before it were never seen; the buffer was reset to start here.
    Gap,
}

/// One direction of one TCP connection.
#[derive(Debug, Default)]
pub(crate) struct Stream {
    /// Sequence number of the next byte we expect, once we've seen one.
    next_seq: Option<u32>,
    /// Bytes received but not yet cut into frames.
    buffer: Vec<u8>,
}

impl Stream {
    /// Feeds one TCP segment, starting at sequence number `seq`.
    pub(crate) fn push(&mut self, seq: u32, payload: &[u8]) -> Push {
        let Some(next) = self.next_seq else {
            self.restart(seq, payload);
            return Push::InOrder;
        };
        // Wrapping distance from what we expect to what arrived.
        let ahead = seq.wrapping_sub(next);
        if ahead == 0 {
            self.append(payload);
            Push::InOrder
        } else if ahead < u32::MAX / 2 {
            // A packet we never saw sits before this one: the bytes in the
            // buffer can't be completed, so start over from here.
            self.restart(seq, payload);
            Push::Gap
        } else {
            // Starts before `next`: a retransmission. Keep any new tail.
            let behind = next.wrapping_sub(seq) as usize;
            match payload.get(behind..) {
                Some(tail) if !tail.is_empty() => {
                    self.append(tail);
                    Push::InOrder
                }
                _ => Push::Duplicate,
            }
        }
    }

    /// Notes a SYN: the first data byte comes right after `seq`.
    pub(crate) fn syn(&mut self, seq: u32) {
        self.next_seq = Some(seq.wrapping_add(1));
        self.buffer.clear();
    }

    /// Cuts the next complete frame from the buffer.
    ///
    /// Returns `None` while the frame is still incomplete. A length over
    /// [`MAX_FRAME`] means we're out of step; the buffer is dropped and
    /// `Some(Err(length))` returned.
    pub(crate) fn next_frame(&mut self) -> Option<Result<Vec<u8>, u64>> {
        let (len, used) = read_varint(&self.buffer)?;
        let size = match usize::try_from(len) {
            Ok(size) if size <= MAX_FRAME => size,
            _ => {
                self.buffer.clear();
                return Some(Err(len));
            }
        };
        let end = used.checked_add(size)?;
        if self.buffer.len() < end {
            return None;
        }
        let frame = self.buffer[used..end].to_vec();
        self.buffer.drain(..end);
        Some(Ok(frame))
    }

    /// Drops whatever is buffered, to resync on the next segment.
    pub(crate) fn reset(&mut self) {
        self.buffer.clear();
    }

    /// Starts the buffer over with `payload`, at `seq`.
    fn restart(&mut self, seq: u32, payload: &[u8]) {
        self.buffer.clear();
        self.next_seq = Some(seq);
        self.append(payload);
    }

    /// Adds in-order bytes and moves `next_seq` past them.
    fn append(&mut self, payload: &[u8]) {
        self.buffer.extend_from_slice(payload);
        // TCP sequence numbers wrap at 2^32, and so does a segment's length.
        #[allow(clippy::cast_possible_truncation)]
        let len = payload.len() as u32;
        self.next_seq = self.next_seq.map(|next| next.wrapping_add(len));
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn cuts_frames_split_across_segments() {
        let mut stream = Stream::default();
        stream.syn(99);
        assert_eq!(stream.push(100, &[3, 0xaa]), Push::InOrder);
        assert_eq!(stream.next_frame(), None);
        assert_eq!(stream.push(102, &[0xbb, 0xcc, 1, 0xdd]), Push::InOrder);
        assert_eq!(stream.next_frame(), Some(Ok(vec![0xaa, 0xbb, 0xcc])));
        assert_eq!(stream.next_frame(), Some(Ok(vec![0xdd])));
        assert_eq!(stream.next_frame(), None);
    }

    #[test]
    fn drops_retransmissions_and_keeps_new_tails() {
        let mut stream = Stream::default();
        stream.push(10, &[2, 0x01]);
        assert_eq!(stream.push(10, &[2, 0x01]), Push::Duplicate);
        assert_eq!(stream.push(11, &[0x01, 0x02]), Push::InOrder);
        assert_eq!(stream.next_frame(), Some(Ok(vec![0x01, 0x02])));
    }

    #[test]
    fn restarts_after_a_gap() {
        let mut stream = Stream::default();
        stream.push(0, &[5, 0x01]);
        assert_eq!(stream.push(50, &[1, 0x09]), Push::Gap);
        assert_eq!(stream.next_frame(), Some(Ok(vec![0x09])));
    }

    #[test]
    fn handles_sequence_wraparound() {
        let mut stream = Stream::default();
        stream.push(u32::MAX, &[2, 0x01]);
        assert_eq!(stream.push(1, &[0x02]), Push::InOrder);
        assert_eq!(stream.next_frame(), Some(Ok(vec![0x01, 0x02])));
    }

    #[test]
    fn oversized_length_resets() {
        let mut stream = Stream::default();
        // 0xff 0xff 0xff 0x7f is 268 435 455, far over MAX_FRAME.
        stream.push(0, &[0xff, 0xff, 0xff, 0x7f, 0x00]);
        assert_eq!(stream.next_frame(), Some(Err(268_435_455)));
        assert_eq!(stream.next_frame(), None);
    }
}
