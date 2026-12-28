//! What a save changed, kept beside the journal instead of a second copy of
//! the audio. Tag writers leave encoded audio alone or move it as a block, so
//! the original is the edited file plus a short list of differing bytes.
use super::storage::{parent, sync_dir};
use crate::{media::Stamp, tools::Cancel};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

const MAGIC: &[u8; 16] = b"DUBPLATE UNDO 1\n";
const CHUNK: usize = 256 * 1024;
/// Matching stretches shorter than this cost more to describe than to store.
const GAP: usize = 24;
/// Unit for finding artwork and text that a tag writer moved.
const BLOCK: usize = 64;
/// Tag regions are smaller than this. Larger changes are compared in place.
const REGION: u64 = 128 * 1024 * 1024;
const COPY: u8 = 1;
const DATA: u8 = 2;
const END: u8 = 0;

/// Digests of the whole file before and after the save.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Undo {
    pub before: String,
    pub after: String,
    /// The reconstructed original while a restore is in progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rebuilt: Option<Stamp>,
    /// Also bind the preserved filesystem metadata and the verified delta.
    #[cfg(target_os = "linux")]
    #[serde(default)]
    pub(crate) metadata: String,
    #[cfg(target_os = "linux")]
    #[serde(default)]
    pub(crate) delta: String,
}

pub(super) fn digest(path: &Path, cancel: &Cancel) -> Result<String> {
    let mut hash = blake3::Hasher::new();
    crate::tag::copy(File::open(path)?, &mut hash, cancel)?;
    Ok(hash.finalize().to_hex().to_string())
}

/// Write the undo file for replacing `original` with `edited`, then prove that
/// it reproduces every byte before the original can be removed.
pub(super) fn record(
    original: &Path,
    edited: &Path,
    path: &Path,
    cancel: &Cancel,
    register: impl FnOnce(&Path) -> Result<()>,
) -> Result<Undo> {
    let old = std::fs::metadata(original)?.len();
    let new = std::fs::metadata(edited)?.len();
    let head = common_start(original, edited, cancel)?;
    let tail = common_end(original, edited, cancel)?.min(old.min(new) - head);
    let mut plans = Vec::new();
    if (old - tail - head).max(new - tail - head) <= REGION {
        plans.push(Layout::Moved { head, tail });
    }
    if plans.is_empty() || old - tail - head > old / 4 {
        // An Ogg save renumbers every page. An M4A save can append its tags
        // and only mark the old ones as free.
        plans.push(Layout::Aligned { turn: head });
        plans.push(Layout::Aligned { turn: old });
    }
    let mut best = None;
    for plan in plans {
        let mut steps = Steps::new(std::io::sink());
        describe(original, edited, plan, &mut steps, cancel)?;
        let cost = steps.finish()?;
        if best.is_none_or(|(least, _)| cost < least) {
            best = Some((cost, plan));
        }
    }
    let (cost, plan) = best.context("No undo data")?;
    let folder = parent(path)?;
    super::storage::space(folder, cost.saturating_add(65536))?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".dubplate-delta-")
        .tempfile_in(folder)?;
    register(tmp.path())?;
    {
        let mut out = BufWriter::new(tmp.as_file_mut());
        out.write_all(MAGIC)?;
        let mut steps = Steps::new(&mut out);
        describe(original, edited, plan, &mut steps, cancel)?;
        steps.finish()?;
        out.flush()?;
    }
    tmp.as_file().sync_all()?;
    #[cfg(all(test, target_os = "linux"))]
    super::crash::stop("delta-written");
    let before = digest(original, cancel)?;
    let mut hash = blake3::Hasher::new();
    rebuild(edited, tmp.path(), &mut hash, cancel)?;
    ensure!(
        hash.finalize().to_hex().as_str() == before,
        "Could not verify the undo data"
    );
    let undo = Undo {
        before,
        after: digest(edited, cancel)?,
        rebuilt: None,
        #[cfg(target_os = "linux")]
        metadata: super::storage::fingerprint(original)?,
        #[cfg(target_os = "linux")]
        delta: digest(tmp.path(), cancel)?,
    };
    tmp.persist_noclobber(path)
        .context("Cannot store the undo data")?;
    sync_dir(folder)?;
    Ok(undo)
}

#[cfg(target_os = "linux")]
impl Undo {
    pub(super) fn check_version(&self, path: &Path, expected: &str, cancel: &Cancel) -> Result<()> {
        let stamp = Stamp::read(path)?;
        ensure!(
            super::storage::fingerprint(path)? == self.metadata,
            "File metadata changed since staging"
        );
        ensure!(
            digest(path, cancel)? == expected,
            "File content changed since staging"
        );
        stamp.check(path)
    }

    pub(super) fn check_delta(&self, path: &Path) -> Result<()> {
        let stamp = Stamp::read(path)?;
        ensure!(
            digest(path, &Cancel::default())? == self.delta,
            "The undo data changed"
        );
        stamp.check(path)
    }

    pub(super) fn verify_rebuild(&self, edited: &Path, path: &Path) -> Result<()> {
        self.check_delta(path)?;
        let mut hash = blake3::Hasher::new();
        rebuild(edited, path, &mut hash, &Cancel::default())?;
        ensure!(
            hash.finalize().to_hex().as_str() == self.before,
            "Cannot reconstruct the original from the saved file and undo data"
        );
        Ok(())
    }
}

/// Reproduce the original from the edited file. Callers compare the digest.
pub(super) fn rebuild(
    edited: &Path,
    path: &Path,
    mut out: impl Write,
    cancel: &Cancel,
) -> Result<()> {
    let mut undo = BufReader::new(File::open(path).context("The undo data is missing")?);
    let mut edited = File::open(edited)?;
    let mut magic = [0; 16];
    undo.read_exact(&mut magic)?;
    ensure!(&magic == MAGIC, "Unknown undo data");
    loop {
        let mut kind = [0];
        undo.read_exact(&mut kind)?;
        if kind[0] == END {
            return Ok(());
        }
        let mut number = || -> Result<u64> {
            let mut bytes = [0; 8];
            undo.read_exact(&mut bytes)?;
            Ok(u64::from_le_bytes(bytes))
        };
        let count = match kind[0] {
            COPY => {
                let from = number()?;
                let count = number()?;
                edited.seek(SeekFrom::Start(from))?;
                let mut part = (&edited).take(count);
                crate::tag::copy(&mut part, &mut out, cancel)?;
                part.limit()
            }
            DATA => {
                let count = number()?;
                let mut part = (&mut undo).take(count);
                crate::tag::copy(&mut part, &mut out, cancel)?;
                part.limit()
            }
            _ => anyhow::bail!("Damaged undo data"),
        };
        ensure!(count == 0, "Damaged undo data");
    }
}

/// Writes the steps that rebuild the original, joining adjacent copies.
struct Steps<W> {
    out: W,
    size: u64,
    from: u64,
    count: u64,
}
impl<W: Write> Steps<W> {
    fn new(out: W) -> Self {
        Self {
            out,
            size: 0,
            from: 0,
            count: 0,
        }
    }
    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        self.size += bytes.len() as u64;
        self.out.write_all(bytes)?;
        Ok(())
    }
    fn copy(&mut self, from: u64, count: u64) -> Result<()> {
        if self.count > 0 && self.from + self.count == from {
            self.count += count;
        } else if count > 0 {
            self.flush()?;
            (self.from, self.count) = (from, count);
        }
        Ok(())
    }
    fn data(&mut self, bytes: &[u8]) -> Result<()> {
        if !bytes.is_empty() {
            self.flush()?;
            self.put(&[DATA])?;
            self.put(&(bytes.len() as u64).to_le_bytes())?;
            self.put(bytes)?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        if self.count > 0 {
            self.put(&[COPY])?;
            self.put(&self.from.to_le_bytes())?;
            self.put(&self.count.to_le_bytes())?;
            self.count = 0;
        }
        Ok(())
    }
    fn finish(mut self) -> Result<u64> {
        self.flush()?;
        self.put(&[END])?;
        Ok(self.size)
    }
}

#[derive(Clone, Copy)]
enum Layout {
    /// Only the bytes between a common start and end changed.
    Moved { head: u64, tail: u64 },
    /// Compare at the same position, then from `turn` at the same distance
    /// from the end.
    Aligned { turn: u64 },
}

fn describe(
    original: &Path,
    edited: &Path,
    layout: Layout,
    steps: &mut Steps<impl Write>,
    cancel: &Cancel,
) -> Result<()> {
    match layout {
        Layout::Aligned { turn } => compare(original, edited, turn, steps, cancel),
        Layout::Moved { head, tail } => {
            let region = |path: &Path| -> Result<(Vec<u8>, u64)> {
                let mut file = File::open(path)?;
                let end = file.metadata()?.len() - tail;
                file.seek(SeekFrom::Start(head))?;
                let mut bytes = vec![0; (end - head) as usize];
                file.read_exact(&mut bytes)?;
                Ok((bytes, end))
            };
            let (old, _) = region(original)?;
            let (new, end) = region(edited)?;
            steps.copy(0, head)?;
            find_moved(&old, &new, head, steps, cancel)?;
            steps.copy(end, tail)
        }
    }
}

/// Describe `old` using stretches found anywhere in `new`, which starts at
/// `base` in its file.
fn find_moved(
    old: &[u8],
    new: &[u8],
    base: u64,
    steps: &mut Steps<impl Write>,
    cancel: &Cancel,
) -> Result<()> {
    let mut blocks = HashMap::new();
    for (n, block) in new.as_chunks::<BLOCK>().0.iter().enumerate() {
        blocks.entry(block.as_slice()).or_insert(n * BLOCK);
    }
    let same = |(x, y): &(&u8, &u8)| x == y;
    let (mut done, mut i) = (0, 0);
    while i + BLOCK <= old.len() {
        if i.is_multiple_of(CHUNK) {
            cancel.check()?;
        }
        let Some(&at) = blocks.get(&old[i..i + BLOCK]) else {
            i += 1;
            continue;
        };
        let before = old[done..i].iter().rev().zip(new[..at].iter().rev());
        let before = before.take_while(same).count();
        let count = old[i..].iter().zip(&new[at..]).take_while(same).count();
        steps.data(&old[done..i - before])?;
        steps.copy(base + (at - before) as u64, (before + count) as u64)?;
        i += count;
        done = i;
    }
    steps.data(&old[done..])
}

fn fill(input: &mut File, buffer: &mut [u8]) -> Result<usize> {
    let mut n = 0;
    while n < buffer.len() {
        match input.read(&mut buffer[n..])? {
            0 => break,
            count => n += count,
        }
    }
    Ok(n)
}

fn common_start(a: &Path, b: &Path, cancel: &Cancel) -> Result<u64> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut x, mut y) = (vec![0; CHUNK], vec![0; CHUNK]);
    let mut total = 0;
    loop {
        cancel.check()?;
        let n = fill(&mut a, &mut x)?.min(fill(&mut b, &mut y)?);
        let same = x[..n].iter().zip(&y[..n]).take_while(|(x, y)| x == y);
        let same = same.count();
        total += same as u64;
        if same < CHUNK {
            return Ok(total);
        }
    }
}

fn common_end(a: &Path, b: &Path, cancel: &Cancel) -> Result<u64> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (old, new) = (a.metadata()?.len(), b.metadata()?.len());
    let (mut x, mut y) = (vec![0; CHUNK], vec![0; CHUNK]);
    let mut total = 0;
    loop {
        cancel.check()?;
        let n = (old.min(new) - total).min(CHUNK as u64) as usize;
        a.seek(SeekFrom::Start(old - total - n as u64))?;
        b.seek(SeekFrom::Start(new - total - n as u64))?;
        a.read_exact(&mut x[..n])?;
        b.read_exact(&mut y[..n])?;
        let pairs = x[..n].iter().rev().zip(y[..n].iter().rev());
        let same = pairs.take_while(|(x, y)| x == y).count();
        total += same as u64;
        if same < CHUNK {
            return Ok(total);
        }
    }
}

fn compare(
    original: &Path,
    edited: &Path,
    turn: u64,
    steps: &mut Steps<impl Write>,
    cancel: &Cancel,
) -> Result<()> {
    let (mut a, mut b) = (File::open(original)?, File::open(edited)?);
    let shift = b.metadata()?.len() as i64 - a.metadata()?.len() as i64;
    let (mut x, mut y) = (vec![0; CHUNK], vec![0; CHUNK]);
    let mut at = 0;
    loop {
        cancel.check()?;
        let room = if at < turn { turn - at } else { u64::MAX };
        let n = fill(&mut a, &mut x[..room.min(CHUNK as u64) as usize])?;
        if n == 0 {
            return Ok(());
        }
        // Part of this window can lie before the edited file or past its end.
        let from = at as i64 + if at < turn { 0 } else { shift };
        let low = (from.min(0).unsigned_abs() as usize).min(n);
        b.seek(SeekFrom::Start(from.max(0) as u64))?;
        let high = low + fill(&mut b, &mut y[low..n])?;
        let same = |i: usize| i >= low && i < high && x[i] == y[i];
        let place = |i: usize| (from + i as i64) as u64;
        at += n as u64;
        if low == 0 && high == n && x[..n] == y[..n] {
            steps.copy(place(0), n as u64)?;
            continue;
        }
        let mut i = 0;
        while i < n {
            let first = i;
            while i < n && same(i) {
                i += 1;
            }
            if i > first {
                steps.copy(place(first), (i - first) as u64)?;
            }
            let first = i;
            let mut end = i;
            while i < n && i - end < GAP {
                if !same(i) {
                    end = i + 1;
                }
                i += 1;
            }
            steps.data(&x[first..end])?;
            i = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn moved_audio_and_scattered_changes_stay_small_and_exact() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cancel = Cancel::default();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        let mut state = 7u32;
        let audio: Vec<u8> = (0..CHUNK * 3 + 77)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 24) as u8
            })
            .collect();
        let join = |parts: &[&[u8]]| parts.concat();
        let mut pages = audio.clone();
        for i in (0..pages.len()).step_by(4096) {
            pages[i] ^= 255;
        }
        for (n, (old, new)) in [
            (join(&[b"short", &audio]), join(&[b"a longer tag", &audio])),
            (join(&[&[9; 5000], &audio]), join(&[b"tag", &audio])),
            (join(&[b"moov", &audio]), join(&[b"free", &audio, b"moov"])),
            (join(&[&audio, b"old"]), join(&[&audio, b"rewritten"])),
            (
                join(&[b"tag", &audio, b"4 old", &audio]),
                join(&[b"tag", &audio, b"9 rewritten", &audio]),
            ),
            (join(&[b"one", &audio]), join(&[b"three", &pages])),
            (
                join(&[b"size1", &[7; 90], &audio[..9000], &[5; 40], &audio]),
                join(&[b"size2", &audio[..9000], &[5; 40], b"new", &audio]),
            ),
            (audio.clone(), audio.clone()),
            (audio.clone(), vec![]),
            (vec![], b"new".to_vec()),
        ]
        .into_iter()
        .enumerate()
        {
            fs::write(&a, &old)?;
            fs::write(&b, &new)?;
            let path = dir.path().join(format!("{n}.undo"));
            let undo = record(&a, &b, &path, &cancel, |_| Ok(()))?;
            let mut out = vec![];
            rebuild(&b, &path, &mut out, &cancel)?;
            assert!(out == old, "case {n}");
            assert_eq!(undo.before, digest(&a, &cancel)?);
            let size = fs::metadata(&path)?.len();
            if !new.is_empty() {
                assert!(size < 8000, "case {n}: {size}");
            }
        }
        // Another file, or a damaged record, never passes for the original.
        let path = dir.path().join("0.undo");
        let mut bytes = fs::read(&path)?;
        bytes.truncate(bytes.len() - 1);
        fs::write(&path, bytes)?;
        assert!(rebuild(&b, &path, std::io::sink(), &cancel).is_err());
        Ok(())
    }
}
