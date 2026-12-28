//! The verbs: listing, transfer and basic metadata (docs/map/territory/listing.md,
//! docs/map/territory/file-transfer.md, docs/map/territory/path-verbs.md).

use crate::attrs::{AttrsUpdate, FileAttributes};
use crate::error::{Error, Result, StatusCode};
use crate::protocol::{packet, DirEntry, Handle, OpenFlags, Request, Response};
use crate::session::{Sent, Session};

/// Whether a watched walk or read carries on after the batch or chunk it was just told about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Walk {
    /// Ask the server for the next batch or chunk.
    Continue,
    /// Do not ask again. The handle is still closed and what was read so far is still reported.
    Stop,
}

/// The result of a walk, and **whether it is the whole directory**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// Every entry read, in the order the server sent them.
    pub entries: Vec<DirEntry>,
    /// `true` when the caller answered [`Walk::Stop`] before the server reported `EOF`.
    pub stopped: bool,
}

/// The result of reading a file, and **whether it is the whole file**. The bytes themselves went to
/// the callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Download {
    /// How many bytes were handed to the callback.
    pub bytes: u64,
    /// `true` when the caller answered [`Walk::Stop`] before the server reported `EOF`.
    pub stopped: bool,
}

/// A server handle this crate opened and has not yet closed. Dropped before an
/// `SSH_FXP_CLOSE` has been queued, it queues one and leaves the reply to be discarded
/// (docs/map/invariant/every-handle-is-closed.md).
pub(crate) struct OpenHandle<'a> {
    session: &'a Session,
    handle: Handle,
    closed: bool,
}

impl<'a> OpenHandle<'a> {
    pub(crate) fn new(session: &'a Session, handle: Handle) -> Self {
        Self {
            session,
            handle,
            closed: false,
        }
    }

    pub(crate) fn session(&self) -> &'a Session {
        self.session
    }

    pub(crate) fn handle(&self) -> &Handle {
        &self.handle
    }

    pub(crate) fn send_close(&mut self) -> Result<Sent> {
        let sent = self.session.enqueue(Request::Close {
            handle: self.handle.clone(),
        })?;
        self.closed = true;
        Ok(sent)
    }

    /// Sends `SSH_FXP_CLOSE` on its first poll and waits for the reply.
    pub(crate) async fn close(mut self) -> Result<()> {
        let sent = self.send_close();
        self.session.status_of(sent).await
    }
}

impl Drop for OpenHandle<'_> {
    fn drop(&mut self) {
        if !self.closed {
            let _ = self.send_close();
        }
    }
}

impl Session {
    /// Canonicalises a path, as bytes. Also the way to learn the remote home directory: v3 servers
    /// resolve `.` to it.
    pub async fn real_path(&self, path: &[u8]) -> Result<Vec<u8>> {
        let mut names = self
            .expect_name(Request::RealPath {
                path: path.to_vec(),
            })
            .await?;
        if names.is_empty() {
            return Err(Error::UnexpectedReply {
                expected: "NAME with one entry",
                got: packet::NAME,
            });
        }
        Ok(names.remove(0).filename)
    }

    /// Opens a directory for [`Self::read_dir`]. Close the handle with [`Self::close_handle`];
    /// [`Self::list_dir`] does both for you.
    pub async fn open_dir(&self, path: &[u8]) -> Result<Handle> {
        self.expect_handle(Request::OpenDir {
            path: path.to_vec(),
        })
        .await
    }

    /// One batch of directory entries, of the server's chosen size. `Ok(None)` is the server saying
    /// there are no more.
    pub async fn read_dir(&self, handle: &Handle) -> Result<Option<Vec<DirEntry>>> {
        match self
            .request(Request::ReadDir {
                handle: handle.clone(),
            })
            .await
        {
            Ok(Response::Name(entries)) => Ok(Some(entries)),
            Ok(Response::Status(s)) if s.code == StatusCode::Eof => Ok(None),
            other => Err(unexpected("NAME", other)),
        }
    }

    /// Walks a directory to the end and closes it. `.` and `..` are returned if the server sends
    /// them.
    pub async fn list_dir(&self, path: &[u8]) -> Result<Vec<DirEntry>> {
        self.list_dir_watched(path, &mut |_, _| Walk::Continue)
            .await
            .map(|l| l.entries)
    }

    /// The same walk, with the caller told after every batch and able to end it.
    ///
    /// `on_batch` is handed the batch that just landed and the **running total** read so far, and
    /// answers whether to keep going. It runs only when a batch lands, so a stop waits up to one
    /// round trip; answering [`Walk::Stop`] sends no further request. The handle is closed whichever
    /// way the walk ends — at `EOF`, on a failure, or on a stop, and when this future is dropped, as
    /// soon as the open's reply arrives if it is still due. SFTP has no way to ask how many entries a
    /// directory holds, so there is no total to report against.
    pub async fn list_dir_watched(
        &self,
        path: &[u8],
        on_batch: &mut (dyn FnMut(&[DirEntry], usize) -> Walk + Send),
    ) -> Result<Listing> {
        let dir = OpenHandle::new(self, self.open_dir(path).await?);
        let mut all = Vec::new();
        let mut stopped = false;
        let walk = async {
            while let Some(batch) = self.read_dir(dir.handle()).await? {
                let from = all.len();
                all.extend(batch);
                if on_batch(&all[from..], all.len()) == Walk::Stop {
                    stopped = true;
                    break;
                }
            }
            Ok::<(), Error>(())
        }
        .await;

        let closed = dir.close().await;
        walk?;
        closed?;
        Ok(Listing {
            entries: all,
            stopped,
        })
    }

    /// Opens a file. An empty attributes block is always sent. Close the handle with
    /// [`Self::close_handle`]: unlike [`ReadFile`] and [`WriteFile`], a [`Handle`] does not close itself.
    // The empty block is mandatory in § 6.3 and some servers refuse `open` without it — not stale:
    // docs/map/territory/path-verbs.md.
    pub async fn open_file(&self, path: &[u8], flags: OpenFlags) -> Result<Handle> {
        self.open_file_with(path, flags, AttrsUpdate::new()).await
    }

    /// Opens a file, sending `attrs` for a file this creates — its permissions, say. Close the
    /// handle with [`Self::close_handle`].
    pub async fn open_file_with(
        &self,
        path: &[u8],
        flags: OpenFlags,
        attrs: AttrsUpdate,
    ) -> Result<Handle> {
        self.expect_handle(Request::Open {
            path: path.to_vec(),
            flags,
            attrs,
        })
        .await
    }

    /// Reads at an offset. `Ok(None)` is end of file.
    ///
    /// ⚠️ **A short read is not the end of the file**: the server may return fewer bytes than asked
    /// for. Loop until this returns `None`.
    pub async fn read(&self, handle: &Handle, offset: u64, len: u32) -> Result<Option<Vec<u8>>> {
        match self
            .request(Request::Read {
                handle: handle.clone(),
                offset,
                len,
            })
            .await
        {
            Ok(Response::Data(data)) => Ok(Some(data)),
            Ok(Response::Status(s)) if s.code == StatusCode::Eof => Ok(None),
            other => Err(unexpected("DATA", other)),
        }
    }

    /// Opens a file for reading, driven by the caller. See [`ReadFile`] — and prefer
    /// [`Self::read_file_watched`] unless you genuinely need to pull.
    pub async fn read_file(&self, path: &[u8]) -> Result<ReadFile<'_>> {
        self.read_file_from(path, 0).await
    }

    /// Opens a file for reading and **starts at `offset`**, for resuming a transfer.
    ///
    /// An offset past the end of the file is not an error: the first [`ReadFile::next`] returns
    /// `Ok(None)`.
    pub async fn read_file_from(&self, path: &[u8], offset: u64) -> Result<ReadFile<'_>> {
        let handle = self.open_file(path, OpenFlags::READ).await?;
        Ok(ReadFile {
            open: OpenHandle::new(self, handle),
            offset,
        })
    }

    /// Reads a file from the beginning to the end in requests of `chunk_len` bytes, with the caller
    /// told after every chunk and able to end it — and closes the handle whichever way it ended.
    ///
    /// `on_chunk` is handed the bytes that just arrived **and the running total**, and answers
    /// whether to keep going. It runs only when a chunk lands, so a stop waits up to one round trip;
    /// answering [`Walk::Stop`] sends no further request. Nothing is
    /// written anywhere and nothing is kept: the bytes are the callback's. A short read is not
    /// treated as the end; only the server's `EOF` is. A zero-length `DATA` reply is passed on as
    /// an empty chunk. Dropping this future also closes the handle, as soon as the open's reply
    /// arrives if it is still due, and reports nothing.
    pub async fn read_file_watched(
        &self,
        path: &[u8],
        chunk_len: u32,
        on_chunk: &mut (dyn FnMut(&[u8], u64) -> Walk + Send),
    ) -> Result<Download> {
        let mut open = self.read_file(path).await?;
        let mut read = 0u64;
        let mut stopped = false;
        let walk = async {
            while let Some(chunk) = open.next(chunk_len).await? {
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

/// A file open for reading on the server, **driven by the caller** — for a destination that must
/// itself drive a loop, such as a remote-to-remote copy. Prefer
/// [`Session::read_file_watched`] wherever the destination is passive.
///
/// **Call [`Self::close`] to learn how the close went.** Dropped without it, the handle is still
/// closed, and a failure of that close goes unseen.
pub struct ReadFile<'a> {
    open: OpenHandle<'a>,
    offset: u64,
}

impl ReadFile<'_> {
    /// The next chunk of up to `len` bytes, or `None` at end of file. A short chunk is not the end.
    /// The offset advances by what arrived.
    pub async fn next(&mut self, len: u32) -> Result<Option<Vec<u8>>> {
        match self
            .open
            .session()
            .read(self.open.handle(), self.offset, len)
            .await?
        {
            Some(data) => {
                self.offset += data.len() as u64;
                Ok(Some(data))
            }
            None => Ok(None),
        }
    }

    /// The server's stated read length ([`Session::server_read_len`]).
    pub fn server_read_len(&self) -> Option<u32> {
        self.open.session().server_read_len()
    }

    /// Hands the handle back to the server and reports how that went.
    pub async fn close(self) -> Result<()> {
        self.open.close().await
    }
}

/// A file open for writing on the server, **driven by the caller** — for a source that must
/// `await` between chunks, such as a remote-to-remote copy. The mirror of [`ReadFile`]; prefer
/// [`Session::write_file_watched`] where a synchronous [`Feed`] will do.
///
/// **Call [`Self::close`] to learn how the close went**, as on [`ReadFile`].
pub struct WriteFile<'a> {
    open: OpenHandle<'a>,
    offset: u64,
}

impl WriteFile<'_> {
    /// Writes `data` at the current offset: all of it, or an error. `data` may not exceed
    /// [`Self::max_chunk`].
    pub async fn write(&mut self, data: &[u8]) -> Result<()> {
        self.open
            .session()
            .write(self.open.handle(), self.offset, data)
            .await?;
        self.offset += data.len() as u64;
        Ok(())
    }

    /// How many bytes the server has acknowledged.
    pub fn written(&self) -> u64 {
        self.offset
    }

    /// The largest `data` [`Self::write`] will accept — the twin of [`Session::max_read_len`]: the
    /// smaller of what fits the outbound packet with this file's handle and the server's stated
    /// write bound, if any. It depends on the handle's length, so it is per file.
    pub fn max_chunk(&self) -> usize {
        self.open.session().max_write_len(self.open.handle())
    }

    /// Hands the handle back and reports how that went.
    pub async fn close(self) -> Result<()> {
        self.open.close().await
    }
}

/// What the caller has for the next chunk of an upload. "No more bytes" and "stop" are different
/// answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Feed {
    /// Write these. May be shorter than the length asked for; only the caller knows what its
    /// source had.
    Bytes(Vec<u8>),
    /// The file is complete.
    Done,
    /// Stop. The user cancelled, or the source could not be read any further.
    Stop,
}

/// The result of writing a file, and **whether it is the whole file**. A stopped upload leaves the
/// first `bytes` bytes on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Upload {
    /// How many bytes the server acknowledged.
    pub bytes: u64,
    /// `true` when the caller answered [`Feed::Stop`] before saying [`Feed::Done`].
    pub stopped: bool,
}

impl Session {
    /// Opens a file for writing, created and truncated, driven by the caller. See [`WriteFile`] —
    /// and prefer [`Self::write_file_watched`] unless the source is itself asynchronous.
    pub async fn write_file(&self, path: &[u8]) -> Result<WriteFile<'_>> {
        let handle = self
            .open_file(
                path,
                OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE,
            )
            .await?;
        Ok(WriteFile {
            open: OpenHandle::new(self, handle),
            offset: 0,
        })
    }

    /// Opens an **existing** file for writing, truncated: `WRITE | TRUNCATE` without `CREATE`, so a
    /// missing file is refused (`NoSuchFile`) rather than made. The file keeps its inode, owner and
    /// permissions. `TRUNCATE` without `CREATE` is outside the draft, which requires both; OpenSSH's
    /// server accepts it.
    pub async fn overwrite_file(&self, path: &[u8]) -> Result<WriteFile<'_>> {
        let handle = self
            .open_file(path, OpenFlags::WRITE | OpenFlags::TRUNCATE)
            .await?;
        Ok(WriteFile {
            open: OpenHandle::new(self, handle),
            offset: 0,
        })
    }

    /// Opens a file for writing and **continues from `offset`, keeping what is already there** —
    /// `WRITE | CREATE`, with neither `TRUNCATE` nor `APPEND`, for resuming a transfer.
    ///
    /// The caller must know that the bytes already at the destination are a correct prefix of the
    /// source; nothing on the wire can confirm it.
    pub async fn write_file_from(&self, path: &[u8], offset: u64) -> Result<WriteFile<'_>> {
        let handle = self
            .open_file(path, OpenFlags::WRITE | OpenFlags::CREATE)
            .await?;
        Ok(WriteFile {
            open: OpenHandle::new(self, handle),
            offset,
        })
    }

    /// Writes a file from the beginning, created and truncated, asking the caller for each chunk —
    /// and closes the handle whichever way it ended.
    ///
    /// `next` is asked for up to `chunk_len` bytes each time and answers with a [`Feed`]; the caller
    /// sizes `chunk_len`, for example by [`WriteFile::max_chunk`]. Each write is all or an error,
    /// so the count in [`Upload`] is exact. An endless run of empty `Feed::Bytes` loops. Dropping this
    /// future also closes the handle, as soon as the open's reply arrives if it is still due, and
    /// reports nothing.
    pub async fn write_file_watched(
        &self,
        path: &[u8],
        chunk_len: u32,
        next: &mut (dyn FnMut(u32) -> Feed + Send),
    ) -> Result<Upload> {
        let mut open = self.write_file(path).await?;
        let mut stopped = false;
        let walk = async {
            loop {
                match next(chunk_len) {
                    Feed::Done => break,
                    Feed::Stop => {
                        stopped = true;
                        break;
                    }
                    Feed::Bytes(data) => open.write(&data).await?,
                }
            }
            Ok::<(), Error>(())
        }
        .await;

        let written = open.written();
        let closed = open.close().await;
        walk?;
        closed?;
        Ok(Upload {
            bytes: written,
            stopped,
        })
    }
}

impl Session {
    /// Writes `data` at `offset`: all of it, or an error. Data longer than the server's stated
    /// write bound is refused with [`Error::TooLong`] before it is sent.
    pub async fn write(&self, handle: &Handle, offset: u64, data: &[u8]) -> Result<()> {
        let req = self.write_request(handle, offset, data)?;
        self.expect_ok(req).await
    }

    /// The largest `SSH_FXP_WRITE` data for this handle: what fits the outbound packet, lowered to
    /// the server's stated write bound.
    pub(crate) fn max_write_len(&self, handle: &Handle) -> usize {
        let handle_len = handle.as_bytes().len();
        let ours = self
            .config()
            .max_outbound_packet
            .saturating_sub(crate::session::WRITE_OVERHEAD + handle_len);
        match self.server_write_len(handle_len) {
            Some(theirs) => ours.min(theirs),
            None => ours,
        }
    }

    /// A write request, or [`Error::TooLong`] above the server's stated write bound. The outbound
    /// ceiling is checked in `enqueue`.
    pub(crate) fn write_request(
        &self,
        handle: &Handle,
        offset: u64,
        data: &[u8],
    ) -> Result<Request> {
        if let Some(limit) = self.server_write_len(handle.as_bytes().len()) {
            if data.len() > limit {
                return Err(Error::TooLong {
                    len: data.len() as u64,
                    limit: limit as u64,
                });
            }
        }
        Ok(Request::Write {
            handle: handle.clone(),
            offset,
            data: data.to_vec(),
        })
    }

    /// Releases a file or directory handle. Every handle from [`Self::open_dir`],
    /// [`Self::open_file`] or [`Self::open_file_with`] needs this; servers allow only so many open.
    pub async fn close_handle(&self, handle: &Handle) -> Result<()> {
        self.expect_ok(Request::Close {
            handle: handle.clone(),
        })
        .await
    }

    /// Follows symlinks.
    pub async fn stat(&self, path: &[u8]) -> Result<FileAttributes> {
        self.expect_attrs(Request::Stat {
            path: path.to_vec(),
        })
        .await
    }

    /// Does **not** follow symlinks, so a link reports as a link.
    pub async fn lstat(&self, path: &[u8]) -> Result<FileAttributes> {
        self.expect_attrs(Request::LStat {
            path: path.to_vec(),
        })
        .await
    }

    /// An open file's attributes.
    pub async fn fstat(&self, handle: &Handle) -> Result<FileAttributes> {
        self.expect_attrs(Request::FStat {
            handle: handle.clone(),
        })
        .await
    }

    /// Changes attributes. An empty update is not sent.
    pub async fn set_stat(&self, path: &[u8], attrs: AttrsUpdate) -> Result<()> {
        if attrs.is_empty() {
            return Ok(());
        }
        self.expect_ok(Request::SetStat {
            path: path.to_vec(),
            attrs,
        })
        .await
    }

    /// Changes an open file's attributes. An empty update is not sent.
    pub async fn set_stat_handle(&self, handle: &Handle, attrs: AttrsUpdate) -> Result<()> {
        match fset_stat_request(handle, attrs) {
            Some(req) => self.expect_ok(req).await,
            None => Ok(()),
        }
    }

    /// Deletes a file. For a directory, use [`Self::rmdir`].
    pub async fn remove(&self, path: &[u8]) -> Result<()> {
        self.expect_ok(Request::Remove {
            path: path.to_vec(),
        })
        .await
    }

    /// Moves `from` to `to`. Under SFTP v3 it is an error if `to` already exists.
    pub async fn rename(&self, from: &[u8], to: &[u8]) -> Result<()> {
        self.expect_ok(Request::Rename {
            from: from.to_vec(),
            to: to.to_vec(),
        })
        .await
    }

    /// Creates a directory, with the server's default permissions.
    pub async fn mkdir(&self, path: &[u8]) -> Result<()> {
        self.expect_ok(Request::MkDir {
            path: path.to_vec(),
            attrs: AttrsUpdate::new(),
        })
        .await
    }

    /// Deletes an empty directory.
    pub async fn rmdir(&self, path: &[u8]) -> Result<()> {
        self.expect_ok(Request::RmDir {
            path: path.to_vec(),
        })
        .await
    }

    /// The target of a symlink, as bytes.
    pub async fn read_link(&self, path: &[u8]) -> Result<Vec<u8>> {
        let mut names = self
            .expect_name(Request::ReadLink {
                path: path.to_vec(),
            })
            .await?;
        if names.is_empty() {
            return Err(Error::UnexpectedReply {
                expected: "NAME with one entry",
                got: packet::NAME,
            });
        }
        Ok(names.remove(0).filename)
    }

    async fn expect_ok(&self, req: Request) -> Result<()> {
        self.status_of(self.enqueue(req)).await
    }

    pub(crate) async fn status_of(&self, sent: Result<Sent>) -> Result<()> {
        status_ok(self.reply_to(&mut sent?).await)
    }

    async fn expect_handle(&self, req: Request) -> Result<Handle> {
        match self.request(req).await {
            Ok(Response::Handle(h)) => Ok(h),
            other => Err(unexpected("HANDLE", other)),
        }
    }

    async fn expect_attrs(&self, req: Request) -> Result<FileAttributes> {
        match self.request(req).await {
            Ok(Response::Attrs(a)) => Ok(a),
            other => Err(unexpected("ATTRS", other)),
        }
    }

    async fn expect_name(&self, req: Request) -> Result<Vec<DirEntry>> {
        match self.request(req).await {
            Ok(Response::Name(n)) => Ok(n),
            other => Err(unexpected("NAME", other)),
        }
    }
}

pub(crate) fn fset_stat_request(handle: &Handle, attrs: AttrsUpdate) -> Option<Request> {
    (!attrs.is_empty()).then(|| Request::FSetStat {
        handle: handle.clone(),
        attrs,
    })
}

/// `Ok` for a `STATUS` of `OK`, and the failure otherwise: `EOF` answers a read or a walk, not this.
pub(crate) fn status_ok(got: Result<Response>) -> Result<()> {
    match got {
        Ok(Response::Status(s)) if s.code == StatusCode::Ok => Ok(()),
        Ok(Response::Status(s)) => Err(Error::Status(s)),
        other => Err(unexpected("STATUS", other)),
    }
}

/// Turns "the reply was not the kind this verb needed" into an error; a `STATUS` becomes
/// [`Error::Status`] (docs/map/territory/errors.md).
pub(crate) fn unexpected(expected: &'static str, got: Result<Response>) -> Error {
    match got {
        Ok(Response::Status(s)) => Error::Status(s),
        Ok(other) => Error::UnexpectedReply {
            expected,
            got: other.packet_type(),
        },
        Err(e) => e,
    }
}
