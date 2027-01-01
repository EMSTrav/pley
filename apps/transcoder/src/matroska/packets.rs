// SPDX-License-Identifier: AGPL-3.0-only
//! What a probe asks of a Matroska file's packets, read from its blocks: where
//! its tracks end, and the first packets of its video. Starting ffprobe for
//! each takes longer than reading them. Files this does not model exactly are
//! refused, and the caller asks ffprobe.

use std::collections::HashMap;

use super::*;

/// The most blocks looked at for where the tracks end: minutes of a film.
const MOST_BLOCKS: usize = 200_000;
/// The most looked at for a video's first packets, other tracks' between them.
const MOST_FIRST_BLOCKS: usize = 5_000;
/// The fewest blocks of a track that tell how long each lasts.
const FEWEST_TIMED: usize = 8;
/// Sound whose every packet lasts as long as the one before, so that the
/// packets' times tell for how long where the file doesn't say.
const EVEN_CODECS: [&[u8]; 8] =
    [b"A_AAC", b"A_AC3", b"A_EAC3", b"A_DTS", b"A_TRUEHD", b"A_MPEG/L3", b"A_MPEG/L2", b"A_OPUS"];

type Reader = BufReader<Source>;

/// A block's head, and where its data is.
struct BlockAt {
    track: u64,
    /// In ticks.
    time: i64,
    /// How long it says it lasts, in ticks.
    lasts: Option<u64>,
    /// How many packets it holds.
    packets: u64,
    data: Range<u64>,
}

/// When the last packet of each of `media`'s pictures and sounds ends (ms),
/// in the container's own times, by stream index: of those that have packets
/// from the keyframe at or before `from_ms` on.
pub fn ends(path: &Path, media: &MediaInfo, from_ms: i64) -> Result<HashMap<i64, i64>, String> {
    let mut file = BufReader::with_capacity(64 * 1024, Source::open(path).map_err(|e| e.to_string())?);
    let len = file.get_ref().len().map_err(|e| e.to_string())?;
    let layout = layout(&mut file, false, None)?;
    let scale = layout.timestamp_scale(&mut file);
    let tracks = layout.tracks.and_then(|at| child_payload(&mut file, at, TRACKS)).ok_or("no tracks")?;
    let streams = streams(&tracks, media)?;
    let wanted: Vec<(i64, &Track)> = media
        .streams
        .iter()
        .filter(|s| s.kind != StreamKind::Subtitle)
        .filter_map(|s| Some((s.index, streams.get(usize::try_from(s.index).ok()?)?)))
        .collect();
    // Their times are not the packets' (decode times), or count otherwise.
    if wanted.iter().any(|(_, t)| t.scaled || t.codec_id.starts_with(b"V_MS/") || t.codec_id.starts_with(b"A_MS/")) {
        return Err("a track's times count otherwise".into());
    }
    let video = first_video_track(&tracks).ok_or("no video track")?;
    let cues = layout.cues.and_then(|at| child_payload(&mut file, at, CUES)).ok_or("no cues")?;
    let (_, cluster) = cue_times(&cues, video)
        .into_iter()
        .filter(|(time, _)| ticks_to_ms(*time, scale) <= from_ms)
        .max_by_key(|(time, _)| *time)
        .ok_or("no cue before the end")?;
    let at = cluster.and_then(|at| layout.segment.checked_add(at)).ok_or("a cue without its cluster")?;

    // Of each track, its packets' times, and when the last one ends where
    // the file says how long they last (ns).
    let mut found: HashMap<u64, (Vec<i64>, Option<i64>)> = HashMap::new();
    let mut blocks = 0;
    each_block(&mut file, at, len, |_, block| {
        blocks += 1;
        if blocks > MOST_BLOCKS {
            return Err("too many blocks".into());
        }
        let Some((_, track)) = wanted.iter().find(|(_, t)| t.number == block.track) else { return Ok(true) };
        let time = block.time.checked_mul(scale as i64).ok_or("a time out of range")?;
        // FFmpeg takes an MP3 packet for whole where the block says that only
        // part of it is heard.
        let lasts = match block.lasts.filter(|_| track.codec_id != b"A_MPEG/L3") {
            Some(ticks) => ticks.checked_mul(scale),
            // In whole ticks, as FFmpeg counts it.
            None if track.default_duration > 0 => {
                track.default_duration.checked_mul(block.packets).map(|lasts| lasts - lasts % scale)
            }
            None if block.packets == 1 => None,
            None => return Err("packets in one block, of no known length".into()),
        };
        let (times, end) = found.entry(block.track).or_default();
        times.push(time);
        if let Some(ends) = lasts.and_then(|lasts| time.checked_add_unsigned(lasts)) {
            *end = Some(end.map_or(ends, |end| end.max(ends)));
        }
        Ok(true)
    })?;

    let mut ends = HashMap::new();
    for (index, track) in wanted {
        let Some((times, end)) = found.get_mut(&track.number) else { continue };
        let end = match *end {
            Some(end) => end,
            None => even_end(times, track.codec_id).ok_or("packets of no known length")?,
        };
        let end = end.checked_sub_unsigned(track.codec_delay).ok_or("a time out of range")?;
        ends.insert(index, end.saturating_add(500_000).div_euclid(1_000_000));
    }
    Ok(ends)
}

/// When the last packet at `times` (ns) ends, of a codec whose packets all
/// last as long: `None` when it isn't, or there are gaps between them.
fn even_end(times: &mut [i64], codec: &[u8]) -> Option<i64> {
    if times.len() < FEWEST_TIMED || !EVEN_CODECS.iter().any(|even| codec.starts_with(even)) {
        return None;
    }
    times.sort_unstable();
    let (first, last) = (*times.first()?, *times.last()?);
    let each = last.checked_sub(first)? / (times.len() as i64 - 1);
    // Times are rounded to a tick, a millisecond in nearly every file.
    let even = times.windows(2).all(|w| (w[1] - w[0] - each).abs() <= 2_000_000);
    (even && each > 0).then(|| last.saturating_add(each))
}

/// The first `count` packets of `media`'s stream `index`, `most` bytes of
/// them in all at most.
pub fn first_packets(
    path: &Path,
    media: &MediaInfo,
    index: i64,
    count: usize,
    most: u64,
) -> Result<Vec<Vec<u8>>, String> {
    let mut file = BufReader::with_capacity(64 * 1024, Source::open(path).map_err(|e| e.to_string())?);
    let len = file.get_ref().len().map_err(|e| e.to_string())?;
    let layout = layout(&mut file, false, None)?;
    let tracks = layout.tracks.and_then(|at| child_payload(&mut file, at, TRACKS)).ok_or("no tracks")?;
    let streams = streams(&tracks, media)?;
    let track = usize::try_from(index).ok().and_then(|i| streams.get(i)).ok_or("no such stream")?;
    if !track.encodings.is_empty() {
        return Err("the track is encoded".into());
    }
    let (mut packets, mut left, mut blocks) = (Vec::new(), most, 0);
    each_block(&mut file, layout.segment, len, |file, block| {
        blocks += 1;
        if blocks > MOST_FIRST_BLOCKS {
            return Err("too many blocks".into());
        }
        if block.track != track.number {
            return Ok(true);
        }
        if block.packets != 1 {
            return Err("packets in one block".into());
        }
        let size = block.data.end - block.data.start;
        left = left.checked_sub(size).ok_or("big packets")?;
        seek_to(file, block.data.start)?;
        packets.push(read_payload(file, size).ok_or("a block cut short")?);
        Ok(packets.len() < count)
    })?;
    Ok(packets)
}

fn seek_to(file: &mut Reader, to: u64) -> Result<(), String> {
    let at = file.stream_position().map_err(|e| e.to_string())?;
    let by = i64::try_from(i128::from(to) - i128::from(at)).map_err(|e| e.to_string())?;
    file.seek_relative(by).map_err(|e| e.to_string())
}

/// The head of the element at `at`, which ends by `end`: its id, and where
/// its payload is.
fn element_at(file: &mut Reader, at: u64, end: u64) -> Result<(u32, Range<u64>), String> {
    seek_to(file, at)?;
    let (id, size) = element_header(file).ok_or("the file is cut short")?;
    let data = file.stream_position().map_err(|e| e.to_string())?;
    let ends = data.checked_add(size).filter(|ends| size != UNKNOWN_SIZE && *ends <= end);
    Ok((id, data..ends.ok_or("an element of no known end")?))
}

/// Hands `take` every block from the element at `at` of the segment on, to
/// the file's end (`len`) or until it says to stop, in the file's order.
fn each_block(
    file: &mut Reader,
    mut at: u64,
    len: u64,
    mut take: impl FnMut(&mut Reader, BlockAt) -> Result<bool, String>,
) -> Result<(), String> {
    while at < len {
        let (id, cluster) = element_at(file, at, len)?;
        at = cluster.end;
        if id != CLUSTER {
            continue;
        }
        let (mut time, mut inside) = (None, cluster.start);
        while inside < cluster.end {
            let (id, element) = element_at(file, inside, cluster.end)?;
            inside = element.end;
            let (block, lasts) = match id {
                CLUSTER_TIMESTAMP => {
                    time = uint(&read_payload(file, element.end - element.start).ok_or("the file is cut short")?);
                    continue;
                }
                SIMPLE_BLOCK => (element, None),
                BLOCK_GROUP => {
                    let (mut block, mut lasts, mut part) = (None, None, element.start);
                    while part < element.end {
                        let (id, child) = element_at(file, part, element.end)?;
                        part = child.end;
                        match id {
                            BLOCK => block = Some(child),
                            BLOCK_DURATION => {
                                lasts = uint(&read_payload(file, child.end - child.start).ok_or("cut short")?);
                            }
                            _ => {}
                        }
                    }
                    let Some(block) = block else { continue };
                    (block, lasts)
                }
                _ => continue,
            };
            let time = time.and_then(|time| i64::try_from(time).ok()).ok_or("a cluster without its time")?;
            let block = block_at(file, block, time, lasts)?;
            if !take(file, block)? {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// The block whose payload is at `at`, in a cluster at `time`.
fn block_at(file: &mut Reader, at: Range<u64>, time: i64, lasts: Option<u64>) -> Result<BlockAt, String> {
    const SHORT: &str = "a block cut short";
    seek_to(file, at.start)?;
    let (track, head) = vint(file, false).ok_or(SHORT)?;
    let mut rest = [0u8; 3];
    file.read_exact(&mut rest).map_err(|_| SHORT)?;
    let mut data = at.start + head as u64 + 3;
    let laced = rest[2] & 0x06 != 0;
    let packets = if laced {
        let mut more = [0u8; 1];
        file.read_exact(&mut more).map_err(|_| SHORT)?;
        data += 1;
        u64::from(more[0]) + 1
    } else {
        1
    };
    if data > at.end {
        return Err(SHORT.into());
    }
    let time = time.checked_add(i64::from(i16::from_be_bytes([rest[0], rest[1]]))).ok_or("a time out of range")?;
    Ok(BlockAt { track, time, lasts, packets, data: data..at.end })
}
