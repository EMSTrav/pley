// SPDX-License-Identifier: AGPL-3.0-only
//! What a probe asks of an MP4 or MOV file's packets, read from its sample
//! tables: where its tracks end, and the first packets of its video. Starting
//! ffprobe for each takes longer than reading them. Files this does not model
//! exactly (movie fragments, several edits) are refused, and the caller asks
//! ffprobe.

use std::collections::HashMap;

use pley_transcoder_api::{MediaInfo, StreamKind};

use super::*;

type Source = BufReader<crate::source::Source>;

/// A file's tracks, in the order FFmpeg makes streams of them.
struct Tracks {
    file: Reader<Source>,
    /// The movie's timescale.
    scale: u32,
    tracks: Vec<BoxHead>,
}

impl Tracks {
    fn open(path: &Path) -> Result<Self> {
        let file = crate::source::Source::open(path).map_err(|_| "cannot open the file")?;
        let len = file.len().map_err(|_| "cannot read the file's size")?;
        let mut file = Reader { inner: BufReader::with_capacity(16 * 1024, file), pos: 0 };
        let mut top = TopLevel { pos: 0, len, walked: 0, deadline: None };
        let moov = loop {
            let h = top.next(&mut file)?.ok_or("no movie box (moov)")?;
            if h.kind == *b"moov" {
                break h;
            }
        };
        let (mut scale, mut tracks) = (0, Vec::new());
        for h in file.children(&moov)? {
            match &h.kind {
                b"mvhd" => scale = timescale(&file.head_bytes(&h, 24)?)?,
                b"trak" => tracks.push(h),
                b"mvex" => return Err("movie fragments"),
                b"cmov" => return Err("compressed movie box"),
                _ => {}
            }
        }
        Ok(Self { file, scale, tracks })
    }

    /// The track that is stream `index`, which must be of this `kind`.
    fn read(&mut self, index: i64, kind: StreamKind) -> Result<(Track, Option<EditPlan>)> {
        let trak = usize::try_from(index).ok().and_then(|i| self.tracks.get(i)).copied().ok_or("no such track")?;
        let handler = match kind {
            StreamKind::Video => b"vide",
            StreamKind::Audio => b"soun",
            StreamKind::Subtitle => return Err("not a picture or sound"),
        };
        let track = read_track_of(&mut self.file, &trak, handler)?.ok_or("the tracks don't line up")?;
        if track.tables.count == 0 {
            return Err("a track without samples");
        }
        let edit = edit_plan(&track.edits, self.scale, track.timescale)?;
        Ok((track, edit))
    }
}

/// When the last packet of each of `media`'s pictures and sounds ends (ms),
/// in the container's own times, by stream index.
pub fn ends(path: &Path, media: &MediaInfo) -> Result<HashMap<i64, i64>> {
    let mut tracks = Tracks::open(path)?;
    let mut ends = HashMap::new();
    for stream in media.streams.iter().filter(|s| s.kind != StreamKind::Subtitle) {
        let (track, edit) = tracks.read(stream.index, stream.kind)?;
        let (time, mut lasts) = last_packet(&track.tables, edit.as_ref(), stream.kind)?;
        // FFmpeg takes these packets for whole where the file says that only
        // part of the last is heard.
        if matches!(stream.codec.as_str(), "ac3" | "eac3" | "mp2" | "mp3") {
            lasts = track.tables.stts.iter().map(|&(_, each)| i128::from(each)).max().unwrap_or(lasts);
        }
        let ms = |ticks: i128| (ticks * 1000 + i128::from(track.timescale) / 2).div_euclid(i128::from(track.timescale));
        ends.insert(stream.index, narrow(ms(time) + ms(lasts))?);
    }
    Ok(ends)
}

/// When the packet of `t` that ends last is shown, and for how long, in media
/// ticks, edited by `edit` as libavformat does ([`edited_keyframes`]).
fn last_packet(t: &Tables, edit: Option<&EditPlan>, kind: StreamKind) -> Result<(i128, i128)> {
    let mut lasting = Runs::new(&t.stts);
    let mut samples = Samples::new(t).map(|s| (s, i128::from(lasting.next().unwrap_or(0))));
    let last = |last: Option<(i128, i128)>, (s, lasts): (Sample, i128)| match last {
        Some((time, lasted)) if time + lasted >= s.cts + lasts => last,
        _ => Some((s.cts, lasts)),
    };
    let Some(edit) = edit else { return samples.fold(None, last).ok_or("no samples") };
    let from = edit.media_time;
    let until = edit.duration.ok_or("edit list without a duration")?.saturating_add(from);
    if kind == StreamKind::Audio {
        // A sound's packets keep their times, those before the edit too
        // (an encoder's priming).
        let (time, lasts) = samples.by_ref().take_while(|(s, _)| s.cts < until).fold(None, last).ok_or("no samples")?;
        // Samples the edit leaves out aren't all dropped.
        if samples.next().is_some() {
            return Err("sound past the edit");
        }
        return Ok((time - from + edit.empty, lasts));
    }
    let start = first_sample(t, edit);
    let (mut first_dts, mut first_cts, mut end) = (None, None, None);
    for (s, lasts) in samples.skip(start).filter(|(s, _)| s.cts >= from && s.cts < until) {
        first_dts.get_or_insert(s.dts);
        first_cts = Some(first_cts.map_or(s.cts, |first: i128| first.min(s.cts)));
        end = last(end, (s, lasts));
    }
    let (Some(first_dts), Some(first_cts), Some((time, lasts))) = (first_dts, first_cts, end) else {
        return Err("no samples in the edit");
    };
    Ok((edit.empty + time - first_dts.max(first_cts), lasts))
}

/// The first `count` packets of `media`'s video stream `index`, `most` bytes
/// of them in all at most.
pub fn first_packets(path: &Path, index: i64, count: usize, most: u64) -> Result<Vec<Vec<u8>>> {
    let mut tracks = Tracks::open(path)?;
    let (track, edit) = tracks.read(index, StreamKind::Video)?;
    let (t, file) = (&track.tables, &mut tracks.file);
    let first = edit.map_or(0, |edit| first_sample(t, &edit)) as u64;
    let last = t.count.min(first + count as u64);
    let mut budget = TABLE_BUDGET;
    let sizes = sample_sizes(file, t.size_table.ok_or("no sample sizes")?, &mut budget)?;
    let offsets = chunk_offsets(file, t.chunk_table.ok_or("no chunks")?, &mut budget)?;

    let (mut packets, mut left) = (Vec::new(), most);
    let (mut sample, mut run) = (0u64, 0);
    for (chunk, &offset) in offsets.iter().enumerate() {
        while t.stsc.get(run + 1).is_some_and(|next| u64::from(next.0) <= chunk as u64 + 1) {
            run += 1;
        }
        let mut at = offset;
        for _ in 0..t.stsc.get(run).ok_or("no chunks")?.1 {
            if sample >= last {
                return Ok(packets);
            }
            let size = sizes.get(sample as usize);
            if sample >= first {
                left = left.checked_sub(size).ok_or("big packets")?;
                let mut packet = vec![0; size as usize];
                file.read_at(at, &mut packet)?;
                packets.push(packet);
            }
            at = at.checked_add(size).ok_or("offset out of range")?;
            sample += 1;
        }
    }
    Ok(packets)
}
