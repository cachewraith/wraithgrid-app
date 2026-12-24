//! A chat's output, numbered from 1 and kept until the window has it on disk (ADR 0006): what lets
//! a window that comes back carry on from its last line, with none missing or doubled. Bounded in
//! memory; older entries move to a private file in the user-data dir. Pure but for that file.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Arc;

/// Above this the oldest entries move to the file, down to half of it.
pub const MEM_MAX: usize = 4 * 1024 * 1024;
/// The file's limit. Past it the CLI's output is left in its pipe until the window catches up.
pub const DISK_MAX: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// One line of the CLI's stdout.
    Line(Arc<str>),
    /// The process ended, as JSON the window reads.
    Exit(Arc<str>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub n: u64,
    /// When it came (ms).
    pub at: i64,
    pub body: Body,
}

impl Entry {
    fn text(&self) -> &str {
        match &self.body {
            Body::Line(t) | Body::Exit(t) => t,
        }
    }
    pub fn size(&self) -> usize {
        self.text().len() + 64
    }
    fn encode(&self, out: &mut Vec<u8>) {
        out.extend(self.n.to_le_bytes());
        out.extend(self.at.to_le_bytes());
        out.push(matches!(self.body, Body::Exit(_)) as u8);
        out.extend((self.text().len() as u64).to_le_bytes());
        out.extend(self.text().as_bytes());
    }
    fn decode(b: &mut &[u8]) -> Option<Entry> {
        fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
            let (a, rest) = b.split_at_checked(n)?;
            *b = rest;
            Some(a)
        }
        let n = u64::from_le_bytes(take(b, 8)?.try_into().ok()?);
        let at = i64::from_le_bytes(take(b, 8)?.try_into().ok()?);
        let exit = take(b, 1)? == [1];
        let len = u64::from_le_bytes(take(b, 8)?.try_into().ok()?) as usize;
        let text: Arc<str> = std::str::from_utf8(take(b, len)?).ok()?.into();
        let body = if exit {
            Body::Exit(text)
        } else {
            Body::Line(text)
        };
        Some(Entry { n, at, body })
    }
}

/// A run of entries in the file.
struct Batch {
    first: u64,
    last: u64,
    offset: u64,
    len: u64,
}

pub struct ChatLog {
    /// Made on the first spill.
    path: PathBuf,
    file: Option<File>,
    file_len: u64,
    batches: VecDeque<Batch>,
    /// The batch last read back, so walking through it reads the file once.
    loaded: Option<(u64, Vec<Entry>)>,
    mem: VecDeque<Entry>,
    mem_bytes: usize,
    /// The number the next entry gets, and the first one not dropped yet.
    next: u64,
    first: u64,
    mem_max: usize,
    disk_max: u64,
    /// The last spill failed (a full disk): memory is all there is until one works.
    stuck: bool,
}

impl ChatLog {
    pub fn new(path: PathBuf) -> Self {
        Self::with_limits(path, MEM_MAX, DISK_MAX)
    }

    pub fn with_limits(path: PathBuf, mem_max: usize, disk_max: u64) -> Self {
        ChatLog {
            path,
            file: None,
            file_len: 0,
            batches: VecDeque::new(),
            loaded: None,
            mem: VecDeque::new(),
            mem_bytes: 0,
            next: 1,
            first: 1,
            mem_max,
            disk_max,
            stuck: false,
        }
    }

    /// The first entry still kept (`last() + 1` when there is none).
    pub fn first(&self) -> u64 {
        self.first
    }

    /// The newest entry's number; 0 before the first.
    pub fn last(&self) -> u64 {
        self.next - 1
    }

    pub fn push(&mut self, at: i64, body: Body) -> u64 {
        let e = Entry {
            n: self.next,
            at,
            body,
        };
        self.next += 1;
        self.mem_bytes += e.size();
        self.mem.push_back(e);
        if self.mem_bytes > self.mem_max {
            self.spill();
        }
        self.next - 1
    }

    /// No more output may be read for now: what is kept is at its limit, on disk and in memory.
    pub fn is_full(&self) -> bool {
        self.mem_bytes > self.mem_max && (self.stuck || self.file_len >= self.disk_max)
    }

    /// Moves the oldest entries to the file. On an error they stay in memory.
    fn spill(&mut self) {
        if self.file_len >= self.disk_max {
            return;
        }
        let (mut bytes, mut take) = (Vec::new(), 0);
        let mut left = self.mem_bytes;
        while left > self.mem_max / 2 && take < self.mem.len() {
            left -= self.mem[take].size();
            self.mem[take].encode(&mut bytes);
            take += 1;
        }
        if take == 0 {
            return;
        }
        if let Err(e) = self.append(&bytes) {
            if !self.stuck {
                eprintln!("chat log: {e}");
            }
            self.stuck = true;
            return;
        }
        self.stuck = false;
        self.batches.push_back(Batch {
            first: self.mem[0].n,
            last: self.mem[take - 1].n,
            offset: self.file_len,
            len: bytes.len() as u64,
        });
        self.file_len += bytes.len() as u64;
        self.mem.drain(..take);
        self.mem_bytes = left;
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.file.is_none() {
            let mut o = fs::OpenOptions::new();
            o.read(true).write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            self.file = Some(o.open(&self.path)?);
        }
        let Some(f) = self.file.as_mut() else {
            return Ok(());
        };
        // Always at the known end: a part of a failed write is written over.
        f.seek(SeekFrom::Start(self.file_len))?;
        f.write_all(bytes)
    }

    fn load(&mut self, batch: usize) -> io::Result<()> {
        let b = &self.batches[batch];
        if self.loaded.as_ref().is_some_and(|(f, _)| *f == b.first) {
            return Ok(());
        }
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "damaged chat log");
        let f = self.file.as_mut().ok_or_else(bad)?;
        f.seek(SeekFrom::Start(b.offset))?;
        let mut bytes = vec![0u8; b.len as usize];
        f.read_exact(&mut bytes)?;
        let mut rest = &bytes[..];
        let mut entries = Vec::new();
        while !rest.is_empty() {
            entries.push(Entry::decode(&mut rest).ok_or_else(bad)?);
        }
        self.loaded = Some((b.first, entries));
        Ok(())
    }

    /// Entries from `from` on, in order: about `max` bytes of them, at least one when there is one.
    pub fn read(&mut self, from: u64, max: usize) -> io::Result<Vec<Entry>> {
        let from = from.max(self.first);
        let mut out = Vec::new();
        let mut size = 0;
        let mut add = |e: &Entry| {
            if !out.is_empty() && size + e.size() > max {
                return false;
            }
            size += e.size();
            out.push(e.clone());
            true
        };
        if let Some(i) = self.batches.iter().position(|b| from <= b.last) {
            self.load(i)?;
            if let Some((_, entries)) = &self.loaded {
                for e in entries.iter().filter(|e| e.n >= from) {
                    if !add(e) {
                        break;
                    }
                }
            }
            // What follows comes with the next read.
            return Ok(out);
        }
        self.loaded = None;
        let Some(head) = self.mem.front().map(|e| e.n) else {
            return Ok(out);
        };
        let at = (from.saturating_sub(head) as usize).min(self.mem.len());
        for e in self.mem.range(at..) {
            if !add(e) {
                break;
            }
        }
        Ok(out)
    }

    /// The window has everything up to `saved` on disk: it goes.
    pub fn trim(&mut self, saved: u64) {
        let saved = saved.min(self.last());
        if saved < self.first {
            return;
        }
        self.first = saved + 1;
        while self.batches.front().is_some_and(|b| b.last <= saved) {
            self.batches.pop_front();
        }
        if self.batches.is_empty() {
            self.loaded = None;
            if let Some(f) = self.file.as_mut().filter(|_| self.file_len > 0) {
                let _ = f.set_len(0);
            }
            self.file_len = 0;
        }
        while self.mem.front().is_some_and(|e| e.n <= saved) {
            if let Some(e) = self.mem.pop_front() {
                self.mem_bytes -= e.size();
            }
        }
        self.stuck = false;
    }
}

impl Drop for ChatLog {
    fn drop(&mut self) {
        if self.file.take().is_some() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("wg-log-{}-{name}", std::process::id()));
        let _ = fs::remove_file(&p);
        p
    }

    fn line(i: u64) -> Body {
        Body::Line(format!("line {i} é {}", "x".repeat((i % 90) as usize)).into())
    }

    fn all(log: &mut ChatLog, mut from: u64) -> Vec<Entry> {
        let mut out = Vec::new();
        loop {
            let got = log.read(from, 700).unwrap();
            let Some(last) = got.last() else { return out };
            from = last.n + 1;
            out.extend(got);
        }
    }

    #[test]
    fn numbers_from_one_and_reads_from_anywhere_across_the_file_and_memory() {
        let path = file("walk");
        let mut log = ChatLog::with_limits(path.clone(), 2000, DISK_MAX);
        assert_eq!((log.first(), log.last()), (1, 0));
        assert!(log.read(1, 100).unwrap().is_empty());
        for i in 1..=500 {
            assert_eq!(log.push(i as i64, line(i)), i);
        }
        assert!(path.exists() && log.mem_bytes <= 2000 && log.mem.len() < 40);
        for from in [1, 2, 37, 250, 480, 499, 500] {
            let got = all(&mut log, from);
            let want: Vec<u64> = (from..=500).collect();
            assert_eq!(got.iter().map(|e| e.n).collect::<Vec<_>>(), want);
            assert!(got
                .iter()
                .all(|e| e.body == line(e.n) && e.at == e.n as i64));
        }
        assert!(log.read(501, 100).unwrap().is_empty());
        drop(log);
        assert!(!path.exists());
    }

    #[test]
    fn what_the_window_saved_goes_and_the_rest_stays() {
        let path = file("trim");
        let mut log = ChatLog::with_limits(path.clone(), 2000, DISK_MAX);
        (1..=300).for_each(|i| {
            log.push(0, line(i));
        });
        log.trim(100);
        assert_eq!(log.first(), 101);
        assert_eq!(all(&mut log, 1)[0].n, 101);
        // An older save point says nothing new, one past the end no more than the end.
        log.trim(50);
        assert_eq!(log.first(), 101);
        log.trim(9999);
        assert_eq!((log.first(), log.last()), (301, 300));
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        assert_eq!(log.push(0, line(301)), 301);
        assert_eq!(all(&mut log, 1).len(), 1);
    }

    #[test]
    fn an_exit_and_a_huge_line_come_back_whole() {
        let mut log = ChatLog::with_limits(file("exit"), 1000, DISK_MAX);
        let big: Arc<str> = "y".repeat(50_000).into();
        log.push(1, Body::Line(big.clone()));
        log.push(2, Body::Exit("{\"code\":0}".into()));
        (0..20).for_each(|i| {
            log.push(3, line(i));
        });
        let got = all(&mut log, 1);
        assert_eq!(got[0].body, Body::Line(big));
        assert_eq!(got[1].body, Body::Exit("{\"code\":0}".into()));
        assert_eq!(got.len(), 22);
    }

    #[test]
    fn full_when_the_disk_is_and_reads_on_once_caught_up() {
        // A folder in the file's place: every spill fails, and nothing is lost.
        let path = file("full");
        fs::create_dir_all(&path).unwrap();
        let mut log = ChatLog::with_limits(path.clone(), 1000, DISK_MAX);
        let mut n = 0;
        while !log.is_full() {
            n += 1;
            log.push(0, line(n));
        }
        assert_eq!(all(&mut log, 1).len() as u64, n);
        log.trim(n);
        assert!(!log.is_full());
        fs::remove_dir_all(&path).unwrap();
        // The file's own limit.
        let mut log = ChatLog::with_limits(path, 1000, 3000);
        let mut n = 0;
        while !log.is_full() {
            n += 1;
            log.push(0, line(n));
        }
        assert_eq!(all(&mut log, 1).len() as u64, n);
    }
}
