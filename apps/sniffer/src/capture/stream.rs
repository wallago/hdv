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
    /// Waiting for an earlier segment.
    Buffered,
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
    /// Future segments held across brief delivery inversions.
    pending: Vec<(u32, Vec<u8>)>,
    /// Timestamp of the first out-of-order packet in milliseconds.
    since: i64,
}

impl Stream {
    /// Feeds one TCP segment, starting at sequence number `seq`.
    pub(crate) fn push(&mut self, seq: u32, payload: &[u8], now: i64) -> Push {
        let Some(next) = self.next_seq else {
            self.restart(seq, payload);
            return Push::InOrder;
        };
        let ahead = seq.wrapping_sub(next);
        if ahead > 0 && ahead < (1 << 31) {
            if self.pending.is_empty() {
                self.since = now;
            }
            if ahead > 1_048_576
                || self.pending.len() >= 128
                || self
                    .pending
                    .iter()
                    .map(|(_, data)| data.len())
                    .sum::<usize>()
                    + payload.len()
                    > MAX_FRAME
            {
                self.pending.clear();
                self.restart(seq, payload);
                return Push::Gap;
            }
            if !self
                .pending
                .iter()
                .any(|(start, data)| *start == seq && data.len() >= payload.len())
            {
                self.pending.push((seq, payload.to_vec()));
            }
            if now.saturating_sub(self.since) < 100 {
                return Push::Buffered;
            }
            // Permanent loss. Resume at the earliest available segment.
            self.buffer.clear();
            self.next_seq = self
                .pending
                .iter()
                .map(|(start, _)| *start)
                .min_by_key(|start| start.wrapping_sub(next));
            self.drain_pending(now);
            return Push::Gap;
        }
        let behind = next.wrapping_sub(seq) as usize;
        if behind >= payload.len() {
            return Push::Duplicate;
        }
        self.append(&payload[behind..]);
        self.drain_pending(now);
        Push::InOrder
    }

    /// Append contiguous bytes once, trimming overlaps across sequence wrap.
    fn drain_pending(&mut self, now: i64) {
        while let Some(next) = self.next_seq {
            let Some(index) = self
                .pending
                .iter()
                .position(|(seq, _)| next.wrapping_sub(*seq) < (1 << 31))
            else {
                break;
            };
            let (seq, data) = self.pending.swap_remove(index);
            if let Some(tail) = data.get(next.wrapping_sub(seq) as usize..) {
                self.append(tail);
            }
            self.since = now;
        }
    }

    /// Notes a SYN: the first data byte comes right after `seq`.
    pub(crate) fn syn(&mut self, seq: u32) {
        self.pending.clear();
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
        assert_eq!(stream.push(100, &[3, 0xaa], 0), Push::InOrder);
        assert_eq!(stream.next_frame(), None);
        assert_eq!(stream.push(102, &[0xbb, 0xcc, 1, 0xdd], 0), Push::InOrder);
        assert_eq!(stream.next_frame(), Some(Ok(vec![0xaa, 0xbb, 0xcc])));
        assert_eq!(stream.next_frame(), Some(Ok(vec![0xdd])));
        assert_eq!(stream.next_frame(), None);
    }

    #[test]
    fn drops_retransmissions_and_keeps_new_tails() {
        let mut stream = Stream::default();
        stream.push(10, &[2, 0x01], 0);
        assert_eq!(stream.push(10, &[2, 0x01], 0), Push::Duplicate);
        assert_eq!(stream.push(11, &[0x01, 0x02], 0), Push::InOrder);
        assert_eq!(stream.next_frame(), Some(Ok(vec![0x01, 0x02])));
    }

    #[test]
    fn restarts_after_a_gap() {
        let mut stream = Stream::default();
        stream.push(0, &[5, 0x01], 0);
        assert_eq!(stream.push(2_000_000, &[1, 0x09], 0), Push::Gap);
        assert_eq!(stream.next_frame(), Some(Ok(vec![0x09])));
    }

    #[test]
    fn handles_sequence_wraparound() {
        let mut stream = Stream::default();
        stream.push(u32::MAX, &[2, 0x01], 0);
        assert_eq!(stream.push(1, &[0x02], 0), Push::InOrder);
        assert_eq!(stream.next_frame(), Some(Ok(vec![0x01, 0x02])));
    }

    #[test]
    fn restores_reordered_overlapping_segments_across_wrap() {
        let mut stream = Stream::default();
        stream.push(u32::MAX - 1, &[4], 0);
        assert_eq!(stream.push(1, &[3, 4], 1), Push::Buffered);
        assert_eq!(stream.push(0, &[2, 3], 2), Push::Buffered);
        assert_eq!(stream.push(u32::MAX, &[1], 3), Push::InOrder);
        assert_eq!(stream.next_frame(), Some(Ok(vec![1, 2, 3, 4])));
    }

    #[test]
    fn resumes_after_permanent_loss() {
        let mut stream = Stream::default();
        stream.push(1, &[8], 0);
        assert_eq!(stream.push(5, &[1, 9], 1), Push::Buffered);
        assert_eq!(stream.push(7, &[1, 8], 105), Push::Gap);
        assert_eq!(stream.next_frame(), Some(Ok(vec![9])));
        assert_eq!(stream.next_frame(), Some(Ok(vec![8])));
    }

    #[test]
    fn oversized_length_resets() {
        let mut stream = Stream::default();
        // 0xff 0xff 0xff 0x7f is 268 435 455, far over MAX_FRAME.
        stream.push(0, &[0xff, 0xff, 0xff, 0x7f, 0x00], 0);
        assert_eq!(stream.next_frame(), Some(Err(268_435_455)));
        assert_eq!(stream.next_frame(), None);
    }
}
