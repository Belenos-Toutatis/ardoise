//! Sharing a narration between the two notes of a split at an instant (« Couper aussi le son »,
//! `docs/design/media.md`, "A narration shared by a split").
//!
//! # Which sound goes where
//!
//! The first sound runs from the start to the cut plus an overlap, the second from the cut less the
//! overlap to the end, so that a word said across the cut is whole in both. Together they always
//! are the whole sound. When the cut is so far from the sound that one of them would be empty, that
//! note gets none and the other the whole of it.
//!
//! The cut is a note time; the sound is in the narration's time base. In note time they are the
//! same clock. In replay time the instant goes through the [`Timeline`] of the source note with the
//! narration's options (its speed, its cut pauses).
//!
//! # In step with the strokes
//!
//! The source note keeps its times, and so does its sound. The new note's times start at its first
//! content ([`Split::origin_ms`]), as they do without a sound: its sound begins before that,
//! at a negative `ARDOISE_START_MS`, like that of every page of live mode. The strokes are not
//! moved to make room: in replay time they could not be, a wait before the first stroke being a
//! pause that the narration's options may cut. `ARDOISE_START_MS` is in whole milliseconds, so the
//! second sound begins at the sample that falls on one, at most a millisecond before the overlap
//! asked for: the sound and the strokes stay in step to the sample.
//!
//! # The packets are copied
//!
//! A piece holds the packets of its span as they are: nothing is decoded nor encoded again (a
//! lesson of hours takes a moment and loses no quality). Opus packets depend on those before them,
//! so a piece that does not begin with the stream starts [`PRE_ROLL`] earlier, and the pre-skip of
//! its `OpusHead` tells every player to drop that (RFC 7845 §4.2, §4.6); its last granule position
//! trims the end to the sample.

use std::borrow::Cow;
use std::ops::Range;
use std::time::Duration;

use ardoise_core::note::Note;
use ardoise_core::ops::Split;

use super::{
    NarrationBase, NarrationHeader, Parsed, StreamPacket, narration_header, packet_frames, parse,
    tags_packet, write_stream,
};
use crate::opus::samples_to_duration;
use crate::replay::Timeline;
use crate::{MediaError, NARRATION_SAMPLE_RATE};

/// Samples per channel decoded and dropped before a piece cut out of a stream, for the decoder to
/// settle: 400 ms, some 3 kB. RFC 7845 §4.6 asks for at least 80 ms, after which the first 20 ms of
/// a piece of our own streams were still as little as 17 dB away from the uncut sound (100 cuts
/// measured); after 200 ms 43 dB, after 400 ms 48 dB. The pre-skip can say 1365 ms.
const PRE_ROLL: u64 = 19_200;

/// Offset of the pre-skip in `OpusHead`.
const HEAD_PRE_SKIP: Range<usize> = 10..12;

const NS_PER_MS: i128 = 1_000_000;
/// Samples per channel in a millisecond.
const FRAMES_PER_MS: i128 = NARRATION_SAMPLE_RATE as i128 / 1000;

/// The narration of each note of a split ([`split_narration`]): `audio.opus` members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitNarration<'a> {
    /// What the source note keeps: its own bytes when it keeps everything, `None` when nothing is
    /// left to it (the cut comes before the sound).
    pub kept: Option<Cow<'a, [u8]>>,
    /// What the new note gets; `None` when the sound ends before the cut.
    pub extracted: Option<Vec<u8>>,
}

/// Shares `audio`, the narration of `source`, between the notes of `split`, which cut `source` at
/// `at_ms` (its note time); `overlap` of the sound on each side of the cut is in both.
///
/// Fails with [`MediaError::InvalidFile`] when `audio` cannot be read. What is returned was read
/// back: the caller can write it in place of `audio`.
pub fn split_narration<'a>(
    audio: &'a [u8],
    source: &Note,
    at_ms: u32,
    split: &Split,
    overlap: Duration,
) -> Result<SplitNarration<'a>, MediaError> {
    let sound = Sound::new(parse(audio)?)?;
    let cut = Cut::new(&sound, source, at_ms, split, overlap)?;
    let kept = if cut.kept_end == sound.length {
        Some(Cow::Borrowed(audio))
    } else {
        sound
            .piece(0..cut.kept_end, sound.parsed.tags.start_ms)?
            .map(Cow::Owned)
    };
    let extracted = sound.piece(cut.moved_start..sound.length, cut.moved_start_ms)?;
    Ok(SplitNarration { kept, extracted })
}

/// Where a narration is cut, in samples per channel of its sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cut {
    /// The first sound is `0..kept_end`.
    kept_end: u64,
    /// The second is `moved_start..` (at most `kept_end`).
    moved_start: u64,
    /// Replay instant of the second sound's first sample in the new note, in the same time base.
    moved_start_ms: i64,
}

impl Cut {
    fn new(
        sound: &Sound,
        source: &Note,
        at_ms: u32,
        split: &Split,
        overlap: Duration,
    ) -> Result<Self, MediaError> {
        let tags = &sound.parsed.tags;
        // The cut, and how much earlier things are in the new note, both in the sound's time base.
        let (cut, shift) = match tags.base {
            NarrationBase::Note => (
                i128::from(at_ms) * NS_PER_MS,
                i128::from(split.origin_ms) * NS_PER_MS,
            ),
            NarrationBase::Replay => {
                let before = Timeline::new(source, &tags.options)?;
                let after = Timeline::new(&split.extracted, &tags.options)?;
                let cut = nanos(before.to_replay(f64::from(at_ms)));
                // One thing drawn in both gives the shift of all: what separates the things that
                // moved is the same in both notes.
                let shift = after.first_shown().map_or(cut, |first| {
                    nanos(before.to_replay(first + f64::from(split.origin_ms)))
                        - nanos(after.to_replay(first))
                });
                (cut, shift)
            }
        };
        let overlap = nanos(overlap);
        let start = i128::from(tags.start_ms) * NS_PER_MS;

        let kept_end = (cut + overlap - start).max(0) * FRAMES_PER_MS;
        let kept_end = to_frames((kept_end + NS_PER_MS - 1) / NS_PER_MS, sound.length);
        let begin = cut - overlap;
        let (moved_start, moved_start_ms) = if begin <= start {
            // All of the sound: its start is told to the nearest millisecond.
            let ms = (start - shift + NS_PER_MS / 2).div_euclid(NS_PER_MS);
            (0, ms)
        } else {
            let ms = (begin - shift).div_euclid(NS_PER_MS);
            let from = (ms * NS_PER_MS + shift - start).max(0) * FRAMES_PER_MS;
            let from = to_frames((from + NS_PER_MS / 2) / NS_PER_MS, sound.length);
            (from, ms)
        };
        Ok(Self {
            kept_end,
            // Rounded to the nearest sample, never past the first sound's end.
            moved_start: moved_start.min(kept_end),
            moved_start_ms: i64::try_from(moved_start_ms).unwrap_or(tags.start_ms),
        })
    }
}

fn nanos(duration: Duration) -> i128 {
    // At most 2^64 seconds: far below i128's limit.
    i128::try_from(duration.as_nanos()).unwrap_or(i128::MAX)
}

/// `frames` (not negative), at most `length`.
fn to_frames(frames: i128, length: u64) -> u64 {
    u64::try_from(frames).unwrap_or(u64::MAX).min(length)
}

/// A narration read up to its packets, with where each of them ends.
struct Sound {
    parsed: Parsed,
    /// Per audio packet: samples per channel from the start of the stream (pre-skip included) to
    /// its end.
    ends: Vec<u64>,
    /// Samples per channel of the sound (without the pre-skip and the end trimming).
    length: u64,
}

impl Sound {
    fn new(parsed: Parsed) -> Result<Self, MediaError> {
        let packets = &parsed.stream.packets;
        let mut ends = Vec::with_capacity(packets.len().saturating_sub(2));
        let mut end = 0u64;
        for index in 2..packets.len() {
            end += packets
                .packet(index)
                .and_then(packet_frames)
                .ok_or_else(|| MediaError::InvalidFile("narration: bad Opus packet".into()))?;
            ends.push(end);
        }
        // A last granule position beyond the packets promises sound that is not there.
        let length = parsed
            .end
            .min(end)
            .saturating_sub(u64::from(parsed.head.pre_skip));
        Ok(Self {
            parsed,
            ends,
            length,
        })
    }

    /// The `audio.opus` holding the samples `span` of this sound, its first one at `start_ms`;
    /// `None` for an empty span.
    fn piece(&self, span: Range<u64>, start_ms: i64) -> Result<Option<Vec<u8>>, MediaError> {
        if span.is_empty() {
            return Ok(None);
        }
        // On the stream's timeline, the pre-skip included.
        let pre_skip = u64::from(self.parsed.head.pre_skip);
        let (from, to) = (pre_skip + span.start, pre_skip + span.end);
        // The packet the pre-roll begins in, and the one the last sample is in.
        let settle = from.saturating_sub(PRE_ROLL);
        let first = self.ends.partition_point(|&end| end <= settle);
        let last = self.ends.partition_point(|&end| end < to);
        let origin = match first.checked_sub(1) {
            Some(before) => self.ends.get(before).copied().unwrap_or(0),
            None => 0,
        };
        let packets: Vec<StreamPacket<'_>> = (first..=last)
            .filter_map(|index| {
                Some(StreamPacket {
                    data: self.parsed.stream.packets.packet(index + 2)?,
                    end: self.ends.get(index)? - origin,
                })
            })
            .collect();

        // The header as it was (channels, output gain), but for the pre-skip.
        let mut head = self
            .parsed
            .stream
            .packets
            .packet(0)
            .unwrap_or_default()
            .to_vec();
        let new_pre_skip =
            u16::try_from(from - origin).map_err(|_| unreadable("the pre-skip is too long"))?;
        head.get_mut(HEAD_PRE_SKIP)
            .ok_or_else(|| unreadable("no OpusHead"))?
            .copy_from_slice(&new_pre_skip.to_le_bytes());
        let tags = &self.parsed.tags;
        let bytes = write_stream(
            &head,
            &tags_packet(tags.base, tags.options, start_ms),
            &packets,
            to - origin,
        )?;

        // The sound this one replaces goes: it is read back first.
        let wanted = NarrationHeader {
            channels: self.parsed.head.channels,
            base: tags.base,
            options: tags.options,
            start_ms,
            duration: samples_to_duration(span.end - span.start),
        };
        if narration_header(&bytes)? != wanted {
            return Err(unreadable("it does not read back as it was cut"));
        }
        Ok(Some(bytes))
    }
}

fn unreadable(what: &str) -> MediaError {
    MediaError::Encoding {
        codec: "Opus",
        message: format!("a piece of the narration: {what}"),
    }
}

#[cfg(test)]
mod tests;
