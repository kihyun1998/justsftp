use std::collections::VecDeque;
use std::num::{NonZeroU32, NonZeroUsize};

use crate::attrs::AttrsUpdate;
use crate::client::{fset_stat_request, status_ok, unexpected, Download, OpenHandle, Walk};
use crate::error::{Error, Result, StatusCode};
use crate::protocol::{Handle, OpenFlags, Request, Response};
use crate::session::{Sent, Session};

struct PendingRead {
    offset: u64,
    len: u32,
    sent: Sent,
}

/// A file open for reading with up to `depth` requests outstanding, handing over its bytes **in
/// file order**.
///
/// Replies that arrive early wait in memory: `depth` chunks from a server that answers what was
/// asked, and at most `depth` times [`crate::Config::max_inbound_packet`] from one that does not,
/// since a reply's length is checked when it reaches the front. The first [`Self::next`] sends
/// `depth` requests whatever the file's size, and each later call sends what the last one took;
/// between calls nothing is sent. Every request gets its own [`crate::Config::request_timeout`] from
/// when it reaches the front of the queue.
///
/// How much depth helps depends on the SSH channel window under this crate, which it cannot see:
/// past what the window holds, more depth moves no more bytes and only waits longer.
///
/// **Other requests on the same [`Session`] wait behind what is outstanding.** Against OpenSSH's
/// server that is about `depth` chunks at the link's rate, so a slow link can make them report
/// [`Error::Timeout`] or [`Error::WriteTimeout`] with nothing wrong. Where they must stay quick, lower
/// the depth. A second [`Session`] over another SFTP channel of the same SSH connection stops the
/// wait growing with depth, but what the SSH channel window already has on its way still goes
/// first, so on a very slow link it helps less than a low depth does.
///
/// **Call [`Self::close`] to learn how the close went.** Dropped without it, the handle is still
/// closed, behind what is already queued, and a failure of that close goes unseen.
pub struct ReadAhead<'a> {
    open: OpenHandle<'a>,
    chunk_len: NonZeroU32,
    depth: usize,
    offset: u64,
    queue: VecDeque<PendingRead>,
    expected_end: Option<u64>,
    end: End,
}

enum End {
    NotReached,
    Reached,
    Reported,
}

impl ReadAhead<'_> {
    /// The next chunk of up to the chunk length, or `None` at end of file: where the server said so,
    /// or where a short chunk stopped at the size given to [`Self::expect_end`]. Any other short chunk
    /// is not the end, and a zero-length reply is passed on as an empty one. Dropping this future loses
    /// nothing; the next call picks up the same chunk.
    ///
    /// A failure is reported after every byte before it. Calling again, after a failure or after
    /// `None`, asks again from [`Self::offset`], as [`crate::ReadFile::next`] does. A reply longer than
    /// was asked for is refused with [`Error::TooLong`].
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>> {
        match self.end {
            End::Reached if self.expected_end == Some(self.offset) => {
                self.end = End::Reported;
                return Ok(None);
            }
            End::Reached | End::Reported => {
                self.queue.clear();
                self.end = End::NotReached;
            }
            End::NotReached => {}
        }
        self.fill()?;
        let Some(front) = self.queue.front_mut() else {
            return Err(Error::Eof);
        };
        let answer = self.open.session().reply_to(&mut front.sent).await;
        let Some(front) = self.queue.pop_front() else {
            return Err(Error::Eof);
        };

        let data = match answer {
            Ok(Response::Data(data)) => data,
            Ok(Response::Status(s)) if s.code == StatusCode::Eof => {
                self.end = End::Reported;
                return Ok(None);
            }
            other => {
                self.queue.clear();
                return Err(unexpected("DATA", other));
            }
        };
        if data.len() as u64 > u64::from(front.len) {
            self.queue.clear();
            return Err(Error::TooLong {
                len: data.len() as u64,
                limit: u64::from(front.len),
            });
        }

        self.offset += data.len() as u64;
        let got = data.len() as u32;
        if got < front.len {
            if got > 0 && self.expected_end == Some(self.offset) {
                self.end = End::Reached;
            } else if !self.ask_for_the_rest(self.offset, front.len - got) {
                self.queue.clear();
            }
        }
        Ok(Some(data))
    }

    /// Gives the size the file is known to have, to save the round trip that asks what follows its last
    /// chunk. `size` is the whole file's, also for a read that started at an offset.
    ///
    /// From then on, a chunk shorter than was asked for that stops exactly at `size` is the last one:
    /// what follows it is not asked for, and [`Self::next`] then answers `None`. Everywhere else the end
    /// still comes from the server, so a size that is too large, too small or 0 cuts nothing off by
    /// itself. Nothing is saved where what is left to read, from the offset the read started at to
    /// `size`, is a multiple of the chunk length. A later call replaces the size.
    ///
    /// ⚠️ **`None` can then mean that `size` was reached, not that the file ends there.** A file that
    /// grew after its size was read, or whose size was stated wrong, ends early where a short chunk
    /// happens to stop at `size`. No byte before that is missing, and calling [`Self::next`] again asks
    /// for more. Where the size is not known, do not call this.
    pub fn expect_end(&mut self, size: u64) {
        self.expected_end = Some(size);
    }

    /// Where the next chunk starts: everything before it has been handed over.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Sends `CLOSE` behind the `READ`s still outstanding, waits for all their replies, each on its own
    /// clock from the front of the queue, and reports how the close went. The bytes still due are
    /// discarded, and no further `READ` is sent. Dropping this future does not wait: the handle is
    /// still closed.
    pub async fn close(mut self) -> Result<()> {
        let session = self.open.session();
        let closing = self.open.send_close();
        while let Some(front) = self.queue.front_mut() {
            if session.reply_to(&mut front.sent).await.is_err() {
                self.queue.clear();
                break;
            }
            self.queue.pop_front();
        }
        session.status_of(closing).await
    }

    fn fill(&mut self) -> Result<()> {
        let mut at = self
            .queue
            .back()
            .map_or(self.offset, |last| last.offset + u64::from(last.len));
        while self.queue.len() < self.depth {
            match self.send(at, self.chunk_len.get()) {
                Ok(pending) => self.queue.push_back(pending),
                Err(_) if !self.queue.is_empty() => break,
                Err(e) => return Err(e),
            }
            at += u64::from(self.chunk_len.get());
        }
        Ok(())
    }

    fn ask_for_the_rest(&mut self, offset: u64, len: u32) -> bool {
        match self.send(offset, len) {
            Ok(pending) => {
                self.queue.push_front(pending);
                true
            }
            Err(_) => false,
        }
    }

    fn send(&self, offset: u64, len: u32) -> Result<PendingRead> {
        let sent = self.open.session().enqueue(Request::Read {
            handle: self.open.handle().clone(),
            offset,
            len,
        })?;
        Ok(PendingRead { offset, len, sent })
    }
}

impl Session {
    /// Opens a file for reading with up to `depth` requests of `chunk_len` bytes outstanding. See
    /// [`ReadAhead`].
    pub async fn read_file_ahead(
        &self,
        path: &[u8],
        chunk_len: NonZeroU32,
        depth: NonZeroUsize,
    ) -> Result<ReadAhead<'_>> {
        self.read_file_ahead_from(path, 0, chunk_len, depth).await
    }

    /// [`Self::read_file_ahead`], starting at `offset`, for resuming a transfer.
    pub async fn read_file_ahead_from(
        &self,
        path: &[u8],
        offset: u64,
        chunk_len: NonZeroU32,
        depth: NonZeroUsize,
    ) -> Result<ReadAhead<'_>> {
        let handle = self.open_file(path, OpenFlags::READ).await?;
        Ok(ReadAhead {
            open: OpenHandle::new(self, handle),
            chunk_len,
            depth: depth.get(),
            offset,
            queue: VecDeque::new(),
            expected_end: None,
            end: End::NotReached,
        })
    }

    /// [`Self::read_file_watched`] with up to `depth` requests outstanding. `on_chunk` is told in file
    /// order. Answering [`Walk::Stop`] sends no further `READ`, and `CLOSE` goes out at once; the bytes
    /// already on their way are waited for and discarded, so a stop can take up to `depth` replies.
    /// Dropping this future also closes the handle, as soon as the open's reply arrives if it is
    /// still due, and reports nothing.
    pub async fn read_file_ahead_watched(
        &self,
        path: &[u8],
        chunk_len: NonZeroU32,
        depth: NonZeroUsize,
        on_chunk: &mut (dyn FnMut(&[u8], u64) -> Walk + Send),
    ) -> Result<Download> {
        let mut open = self.read_file_ahead(path, chunk_len, depth).await?;
        let mut read = 0u64;
        let mut stopped = false;
        let walk = async {
            while let Some(chunk) = open.next().await? {
                read += chunk.len() as u64;
                if on_chunk(&chunk, read) == Walk::Stop {
                    stopped = true;
                    break;
                }
            }
            Ok::<(), Error>(())
        }
        .await;

        let closed = open.close().await;
        walk?;
        closed?;
        Ok(Download {
            bytes: read,
            stopped,
        })
    }
}

struct PendingWrite {
    len: u64,
    sent: Sent,
}

/// A file open for writing with up to `depth` writes outstanding.
///
/// [`Self::write`] returns once the bytes are queued, so **it does not mean the server has them**;
/// [`Self::acknowledged`] says how far it does. Every write gets its own
/// [`crate::Config::write_timeout`] and [`crate::Config::request_timeout`] from when it reaches the
/// front of the queue. As on [`ReadAhead`], past what the SSH channel window holds, more depth moves
/// no more bytes.
///
/// **Other requests on the same [`Session`] wait behind what is outstanding.** Against OpenSSH's
/// server that is about `depth` chunks at the link's rate, so a slow link can make them report
/// [`Error::Timeout`] or [`Error::WriteTimeout`] with nothing wrong. Where they must stay quick, lower
/// the depth. A second [`Session`] over another SFTP channel of the same SSH connection stops the
/// wait growing with depth, but what the SSH channel window already has on its way still goes
/// first, so on a very slow link it helps less than a low depth does.
///
/// ⚠️ **After a failure the file can hold bytes past [`Self::acknowledged`], with a hole before
/// them**: one write can fail while the next is accepted. Resume from that offset, not from the
/// file's size.
///
/// **Call [`Self::close`] or [`Self::close_with`] to learn the outcome.** Dropped without either, the
/// writes already queued still go, then the handle is closed, and nothing says how any of that went.
pub struct WriteBehind<'a> {
    open: OpenHandle<'a>,
    depth: usize,
    offset: u64,
    acknowledged: u64,
    queue: VecDeque<PendingWrite>,
    failed: Option<Error>,
}

/// How a [`WriteBehind`] ended: where it got to, whichever way it went.
#[derive(Debug)]
#[must_use = "`result` says whether the writes landed, and `acknowledged` where to resume if not"]
pub struct Closed {
    /// The offset up to which **every** byte is acknowledged by the server, with no hole before it.
    /// This is where to resume after a failure, not the file's size.
    pub acknowledged: u64,
    /// The first failure among the queued writes and the close, if any.
    pub result: Result<()>,
    /// How the update given to [`WriteBehind::close_with`] went, on its own: a failure here is not in
    /// `result`. `None` if there was nothing to change, or if a write was already known to have failed
    /// and the update was left out.
    ///
    /// After a failed write this can be [`Error::Timeout`] or [`Error::WriteTimeout`] **though the server
    /// applied the update, or still will**. Where a write timed out, the reply to an update already sent
    /// is not waited for, and unless it has arrived by then this is the write's own error. Where the
    /// server refused a write, the wait for the update's reply also covers the writes still ahead of it.
    pub attributes: Option<Result<()>>,
}

impl WriteBehind<'_> {
    /// Queues `data` at the current offset, first waiting for the oldest write if `depth` are
    /// outstanding. `data` may not exceed [`Self::max_chunk`]; a refusal sends nothing and does not end
    /// the file. A write that fails, or that gets no answer in time, does: every later call reports
    /// the same failure. Dropping this future before it returns leaves `data` unqueued.
    pub async fn write(&mut self, data: &[u8]) -> Result<()> {
        self.check()?;
        self.settle_finished()?;
        while self.queue.len() >= self.depth {
            self.settle_oldest().await?;
        }
        let session = self.open.session();
        let req = session.write_request(self.open.handle(), self.offset, data)?;
        let sent = session.enqueue(req)?;
        self.queue.push_back(PendingWrite {
            len: data.len() as u64,
            sent,
        });
        self.offset += data.len() as u64;
        Ok(())
    }

    /// Waits for every queued write. After `Ok`, [`Self::acknowledged`] equals [`Self::offset`].
    pub async fn flush(&mut self) -> Result<()> {
        self.check()?;
        while !self.queue.is_empty() {
            self.settle_oldest().await?;
        }
        Ok(())
    }

    /// The offset up to which **every** byte is acknowledged by the server, with no hole before it.
    /// This is where to resume after a failure.
    pub fn acknowledged(&self) -> u64 {
        self.acknowledged
    }

    /// Where the next [`Self::write`] lands.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// The largest `data` [`Self::write`] will accept; see [`crate::WriteFile::max_chunk`].
    pub fn max_chunk(&self) -> usize {
        self.open.session().max_write_len(self.open.handle())
    }

    /// Sends `CLOSE` behind the writes still outstanding, waits for all their replies, and reports both
    /// with the resume point, whichever way that went. Once a write has failed with [`Error::Timeout`] or
    /// [`Error::WriteTimeout`], here or before, no further reply is waited for, `CLOSE`'s included.
    ///
    /// Dropping this future does not wait: the handle is still closed, and the resume point is lost. To
    /// bound the wait and keep it, bound [`Self::flush`], read [`Self::acknowledged`], and drop the value:
    /// this would wait for the same writes again.
    pub async fn close(self) -> Closed {
        self.close_with(AttrsUpdate::new()).await
    }

    /// [`Self::close`], also changing the file's attributes, its times for one. `attrs` goes by handle
    /// (`SSH_FXP_FSETSTAT`), after the writes and before `CLOSE`, and all of them are sent before any
    /// reply is waited for, so it adds no round trip. How it went is in [`Closed::attributes`], which
    /// cannot always say so after a failed write. An empty update is not sent, and none is sent once a
    /// write is known to have failed.
    ///
    /// ⚠️ **A partial file can end up with the new attributes**: a write can be refused after the update
    /// has gone out, and the server applies it all the same. So matching times do not mean a whole file.
    /// Check [`Closed::result`] and what each [`Self::write`] returned: a write refused for its length
    /// was never sent, and is not in `result`.
    pub async fn close_with(mut self, attrs: AttrsUpdate) -> Closed {
        let _ = self.settle_finished();
        let session = self.open.session();
        let update = fset_stat_request(self.open.handle(), attrs)
            .filter(|_| self.failed.is_none())
            .map(|req| session.enqueue(req));
        let closing = self.open.send_close();

        let written = self.flush().await;
        if let Err(silence @ (Error::Timeout | Error::WriteTimeout)) = &written {
            return Closed {
                acknowledged: self.acknowledged,
                attributes: update.map(|sent| match sent?.try_reply() {
                    Some(answer) => status_ok(answer),
                    None => Err(silence.repeated()),
                }),
                result: written,
            };
        }
        let attributes = match update {
            Some(sent) => Some(session.status_of(sent).await),
            None => None,
        };
        let closed = session.status_of(closing).await;
        Closed {
            acknowledged: self.acknowledged,
            result: written.and(closed),
            attributes,
        }
    }

    fn check(&self) -> Result<()> {
        match &self.failed {
            Some(e) => Err(e.repeated()),
            None => Ok(()),
        }
    }

    fn settle_finished(&mut self) -> Result<()> {
        while let Some(front) = self.queue.front_mut() {
            let Some(answer) = front.sent.try_reply() else {
                return Ok(());
            };
            self.settle(answer)?;
        }
        Ok(())
    }

    async fn settle_oldest(&mut self) -> Result<()> {
        let Some(front) = self.queue.front_mut() else {
            return Ok(());
        };
        let answer = self.open.session().reply_to(&mut front.sent).await;
        self.settle(answer)
    }

    fn settle(&mut self, answer: Result<Response>) -> Result<()> {
        let Some(front) = self.queue.pop_front() else {
            return Ok(());
        };
        match status_ok(answer) {
            Ok(()) => {
                self.acknowledged += front.len;
                Ok(())
            }
            Err(e) => {
                self.queue.clear();
                self.failed = Some(e.repeated());
                Err(e)
            }
        }
    }
}

impl Session {
    /// Opens a file for writing, created and truncated, with up to `depth` writes outstanding. See
    /// [`WriteBehind`].
    pub async fn write_file_behind(
        &self,
        path: &[u8],
        depth: NonZeroUsize,
    ) -> Result<WriteBehind<'_>> {
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE;
        let handle = self.open_file(path, flags).await?;
        Ok(self.write_behind(handle, 0, depth))
    }

    /// Opens a file for writing and continues from `offset`, keeping what is already there — the
    /// flags of [`Self::write_file_from`] and the same duty on the caller: the bytes before `offset`
    /// must be a correct prefix of the source.
    pub async fn write_file_behind_from(
        &self,
        path: &[u8],
        offset: u64,
        depth: NonZeroUsize,
    ) -> Result<WriteBehind<'_>> {
        let handle = self
            .open_file(path, OpenFlags::WRITE | OpenFlags::CREATE)
            .await?;
        Ok(self.write_behind(handle, offset, depth))
    }

    fn write_behind(&self, handle: Handle, offset: u64, depth: NonZeroUsize) -> WriteBehind<'_> {
        WriteBehind {
            open: OpenHandle::new(self, handle),
            depth: depth.get(),
            offset,
            acknowledged: offset,
            queue: VecDeque::new(),
            failed: None,
        }
    }
}
