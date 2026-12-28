# Reference

The pinned record of every outside source a note or a comment relies on. A note links a row here
rather than restating a file and line. Rows were checked against the source at the version named;
a line number belongs to that version only. A map sync (`synced at` in [MAP](MAP.md)) checks notes
against the code and does not re-fetch these rows.

Versions read:

- **russh-sftp 2.4.0** (and 2.1.1 where it differs) — the crate this one was written against.
- **openssh-sftp-protocol 0.24.2** and **ssh_format 0.14.2** — what `openssh-sftp-client` 0.15.8
  resolves to.
- **OpenSSH portable** `master` at `ccc26c76cd47` — `PROTOCOL`, `sftp-server.c`, `sftp-client.c`.
- **OpenSSH portable** at `102bee7f3a87` — the transfer loops, rows R46 to R52, and finishing an upload,
  rows R60 to R62, and the end of a download, row R66.
- **pkg/sftp** at `2385ba05d036` and **paramiko** at `e93073265bd7` — how each finds the end of a file,
  rows R63 to R65.
- **russh 0.63.1** — what PenTerm depends on, and what the throughput was measured over.
- **tokio 1.53.1** — from the local cargo registry, rows R56 and R57.
- **draft-ietf-secsh-filexfer-02** (SFTP v3) and **RFC 4251**.

To re-check a row, fetch the crate with
`curl -sL https://static.crates.io/crates/<name>/<name>-<ver>.crate | tar xz`.

## russh-sftp

| id | path:lines @2.4.0 | what it shows |
|---|---|---|
| R35 | `src/buf.rs:25` | `try_get_string` decodes with `String::from_utf8_lossy` — every filename. |
| R37 | `src/buf.rs:11-20` | `try_get_bytes`: a `u32` length, then that many bytes — the byte operation, unused for filenames. |
| E7 | `src/protocol/file.rs:7-8` | `File { filename: String }`, shared by client and server halves, so its server cannot emit a non-UTF-8 name. |
| R19 | `src/protocol/handle.rs:6-8` | `Handle { handle: String }` — the handle goes through the lossy decode too. |
| R39 | `src/protocol/mod.rs:272-279` | the frame writes `payload.len() + 1`, the type byte counted. |
| R17 | `src/protocol/mod.rs:67` | `VERSION: u32 = 3`, hard-coded. |
| R20 | `src/protocol/symlink.rs:5-9` | `Symlink { linkpath, targetpath }`, in the draft's order. |
| R1 | `src/protocol/file_attrs.rs:25-31` | the `ATTR_*` flag values. |
| R3 | `src/protocol/file_attrs.rs:204-232` | `is_dir`/`is_regular`/`is_symlink` test `FileMode::contains` — a subset test on overlapping type values. |
| R4 | `src/protocol/file_attrs.rs:247-249` | `file_type()` does `unwrap_or_default()` on an absent mode: "unknown" and "mode 0" both give `Other`. |
| E1 | `src/protocol/file_attrs.rs:45-55` | the permission flags have no setuid, setgid or sticky, read with `from_bits_truncate`. |
| R12 | `src/protocol/file_attrs.rs:366-369` | setting only one of uid/gid sends `unwrap_or(0)` for the other. |
| R14 | `src/protocol/file_attrs.rs:371-373` | the permissions field is written as the raw mode word. |
| R15 | `src/protocol/file_attrs.rs:375-378` | setting only one of atime/mtime sends `unwrap_or(0)` for the other. |
| R9a | `src/protocol/file_attrs.rs:380` | `// todo: extended implementation`, in the serialiser. |
| R8 | `src/protocol/file_attrs.rs:404`, `:429-439` | the decoder keeps the `EXTENDED` flag and returns after `mtime`, leaving the tail unread. |
| R6 | `src/protocol/file_attrs.rs:429-438` | the decoder reads atime, then mtime. |
| R11 | `src/protocol/file_attrs.rs:192`, `:287-299` (2.1.1: `:297-311`) | 2.1.1's `impl Default for FileAttributes` sets `size: Some(0)` and every other field to `Some`; 2.4.0 derives `Default` (all `None`) and adds `dummy()`. Commit `1d4d1bd0`, 2026-08-03, *"fix: omit default attributes; dummy() for placeholders (closes #89)"*. |
| E3 | `src/protocol/file_attrs.rs:287-299` | `dummy()` — the attributes a `REALPATH` reply carries. |
| R10 | `src/client/fs/mod.rs:13` | `pub type Metadata = FileAttributes`. |
| R11b | `src/client/session.rs:240-251` | `metadata()` returns the stat attributes verbatim, and `set_metadata()` sends them back as they are, `size` included — a read value written back re-sends `ATTR_SIZE`. |
| E6a | `src/client/session.rs:182-187` | `read_dir` keeps `filename` and `attrs` and drops `longname`. |
| E2 | `src/protocol/status.rs:6-41` | `StatusCode` is a serde enum of nine variants with no catch-all. |
| E4a | `src/protocol/status.rs:46-51` | the STATUS message and language tag are read unconditionally. |
| R27 | `src/client/mod.rs:41-49` | `Config` defaults: `max_packet_len` 262,144, `request_timeout_secs` 10. |
| R25 | `src/client/mod.rs:74` | the reader is called with `read_packet(stream, u32::MAX)`. |
| R26 | `src/utils.rs:21` | `vec![0; length as usize]` — sized by the declared length. |
| R31 | `src/client/mod.rs:88-89`, `:105`, `:121` | a `CancellationToken` shared by the reader and writer tasks. |
| R32 | `src/client/mod.rs:110-127` | a spawned writer task owns the write half and drains an unbounded channel. |
| R33 | `src/client/mod.rs:119` | `let _ = wr.write_all(..)` — a failed write is discarded. |
| R28 | `src/client/rawsession.rs:2` | the pending map is a synchronous `DashMap`. |
| R30 | `src/client/rawsession.rs:31`, `:240` | the pending map is keyed on `Option<u32>`; `None` is the handshake's. |
| R24 | `src/client/rawsession.rs:199-203` | an outbound packet over `max_packet_len` is refused. |
| R23 | `src/client/rawsession.rs:206`, `:218` | the pending map `insert`s with no collision check; a dropped sender surfaces as "sender dropped". |
| R34 | `src/client/rawsession.rs:212-216` | `request()` enqueues, then starts the reply timeout — the clock includes the write. |
| R29 | `src/client/rawsession.rs:239-246` | `init()` goes through the same timed `request` path. |
| E5 | `src/client/rawsession.rs:380` | `write_nowait` returns the reply receiver; `File`'s write path calls it. |
| R55 | `src/client/fs/file.rs:146-154`, `src/client/rawsession.rs:317-323` | `impl Drop for File` calls `close_nowait` unless already closed; it sends `CLOSE` and hands back a receiver nobody keeps. |
| R58 | `src/client/rawsession.rs:39-53` | `SessionInner::reply` ignores a failed send to a dropped receiver, so a `HANDLE` arriving for a timed-out or dropped request is lost. |
| R53 | `src/client/fs/file.rs:181-182`, `:277-281` | `poll_read` awaits one `read` at a time; `poll_write` waits on the oldest ack only at `max_concurrent_writes`. |

### Issues and commits

| id | what it is |
|---|---|
| #17 | *"Read_dir unable to read link file"*. Closed 2024-02-11. |
| #33 | Concurrent requests read mangled packets: a `select!` cancelled a half-read packet. Closed 2024-09-27, fixed with `io::split` and a `CancellationToken`. |
| #36 | `From<FileMode> for FileType` used `contains`. Closed 2024-07-16, fixed to `==`. The `is_*` predicates (R3) still use `contains` in 2.4.0 — the same class at a site #36 did not report. |
| #42 | Support non-UTF-8 file names. **Open** since 2024-07-11. The maintainer, 2024-07-13: *"Replacing `String` with `Vec<u8>` also won't yield results because the packet defines the number of characters, not bytes."* — contradicted by R37. |
| #57 | Some servers refuse `open` with `PermissionDenied` unless `FileAttributes` is sent, while `metadata()` works. Closed 2024-11-05. |
| #89 | The `Default` in R11 made an "empty" attribute set carry `size: Some(0)`. Fixed in 2.4.0 (R11). |
| #95 | The reply timeout starts when `send()` pushes to an unbounded channel, before the socket write (R34). **Open**, created 2026-07-27. |
| `9010bffd` | 2025-02-24, *"fix: swap accessed and modified time assignments"* — in `From<&Metadata>`, the server half's conversion of local metadata, not the wire decoder. |

### The eight upstream traps

Counted over every upstream issue and commit in 2026-08 (PenTerm). Two are real-server quirks:
**#57**, and **chunk size must follow the server's advertised `max_packet_len`, not a constant**
(2026-04-30). Six are implementation traps: **#33**, **#36**, **#89**, **`9010bffd`**, **#17**,
**#95**. Where each lands here: [request pairing](territory/request-pairing.md) (#33, #95),
[file attributes](territory/file-attributes.md) (#36, #89, the atime/mtime order),
[path verbs](territory/path-verbs.md) (#57), [transfer lengths](territory/transfer-lengths.md)
(the chunk size). #17 has no site of its own here: no measurement ties it to a line of this crate.

## openssh-sftp-protocol and ssh_format

| id | path:lines | what it shows |
|---|---|---|
| R2 | openssh-sftp-protocol `src/constants.rs:68-72` | the `ATTR_*` flag values, the same as R1. |
| R18 | openssh-sftp-protocol `src/constants.rs:22` | `SSH2_FILEXFER_VERSION = 3`. |
| R5 | openssh-sftp-protocol `src/file_attrs.rs:313-325` | `get_filetype() -> Option<FileType>`, documented *"filetype is only set by the sftp-server"*. |
| R7 | openssh-sftp-protocol `src/file_attrs.rs:401-404`, test `:549` | atime before mtime, pinned by its own serde test. |
| R13 | openssh-sftp-protocol `src/file_attrs.rs:307-311`, `:349-351` | the type nibble is dropped on write (`Permissions::from_bits_truncate`) before the permissions are serialised. |
| R21 | openssh-sftp-protocol `src/request.rs:276-281` | `SSH_FXP_SYMLINK` is sent as `targetpath, linkpath` — swapped from the draft. |
| R22 | openssh-sftp-protocol `src/response.rs:245-249` | status codes 6 and 7 are rejected at parse time: *"Server MUST NOT return"*. |
| E6b | openssh-sftp-protocol `src/response.rs:191` | `longname` is read and discarded. |
| E4b | openssh-sftp-protocol `src/response.rs:177-180` | the STATUS message and language tag are read unconditionally. |
| R36 | ssh_format `src/de.rs:226` | a string is decoded with `String::from_utf8`, failing as `InvalidStr` — the whole response is rejected. |
| R40 | ssh_format `src/ser.rs:32-36` | the header length counts the type byte. |

## OpenSSH

| id | where | what it shows |
|---|---|---|
| R41 | `PROTOCOL` § 4.8 | `limits@openssh.com`: four `uint64` — max packet, read, write, open handles; *"If the server doesn't enforce a specific limit, then the field may be set to 0."* |
| R21b | `PROTOCOL` § 4.1 | OpenSSH's server reversed `SSH_FXP_SYMLINK`'s arguments and tells clients to send `targetpath, linkpath`. |
| R42 | `sftp-server.c` `process_extended_limits` | writes packet, read, write, handles, in that order. |
| R43 | `sftp-client.c`, after `sftp_get_limits` | the download and upload lengths floor at 64. |
| R44 | `sftp-server.c` `handle_to_string` | a handle is 4 bytes. |
| R45 | `sftp-server.c` `flags_from_portable` | each `SSH2_FXF_*` flag maps to its own `open(2)` flag; `TRUNC` becomes `O_TRUNC` with or without `CREAT`. |

At `102bee7f3a87`:

| id | where | what it shows |
|---|---|---|
| R46 | `sftp-client.c:60`, `:63` | `DEFAULT_COPY_BUFLEN` 32,768, `DEFAULT_NUM_REQUESTS` 64. |
| R47 | `sftp-client.c:1700`, `:1828-1829` | a download starts at one outstanding request and adds one per `DATA` reply up to the limit. |
| R48 | `sftp-client.c:1767-1773` | `DATA` longer than asked is fatal, and so is a second zero-length `DATA`. |
| R49 | `sftp-client.c:1800-1818` | a short reply re-requests its remainder under a new id and shrinks later request lengths. |
| R50 | `sftp-client.c:1790-1795`, `:2219-2226` | the highest acknowledged offset and the highest contiguous one are tracked apart, with a flag for reordering. |
| R51 | `sftp-client.c:2185-2186`, `:2202-2203` | an upload waits at the first request and at `num_requests` outstanding; a failure is remembered, sending stops, and the remaining acks are taken. |
| R52 | `channels.h:224-225` | `CHAN_SES_PACKET_DEFAULT` 32 KiB and `CHAN_SES_WINDOW_DEFAULT` 64 of them. |
| R60 | `sftp-server.c:1820-1892` | `process` takes one packet off the queue and runs its handler to the end before the next. |
| R61 | `sftp-server.c:1026-1088` | `process_fsetstat` changes the open file: size, permissions, times, then owner, and answers with the last failure among them. |
| R62 | `sftp-client.c:2261-2269` | after an upload, `sftp_fsetstat` if attributes are kept, then `sftp_close`, each waiting for its reply; the first's failure does not change the result. |
| R66 | `sftp-client.c:1750-1760`, `:1820-1831` | a download goes on past the expected size, one request at a time, until a `READ` is answered with a `STATUS`, `EOF` at the end of the file. |

## pkg/sftp

| id | path:lines @2385ba05d036 | what it shows |
|---|---|---|
| R63 | `client.go:138-139` | *"Some "read once" servers will delete the file if they receive a stat call on an open file and then the download will fail."* No server is named. |
| R64 | `client.go:1651-1661`, `:1754-1765`, `:1791-1820` | `WriteTo` stats first, unless concurrent reads are turned off, and then reads one request at a time (`:1635-1637`). A file of at most one packet, or not a regular one, is read one request at a time to the end; for the others the size picks the concurrency, and a short reply is written and followed by the next offset, its rest not asked for. It ends on `EOF`. |

## paramiko

| id | path:lines @e93073265bd7 | what it shows |
|---|---|---|
| R65 | `paramiko/sftp_file.py:450-456`, `:471-482` | `prefetch` asks only up to `file_size`, from the caller or else from its own `stat`, which *"can cause exceptions or hangs"*. |

## russh

| id | path:lines @0.63.1 | what it shows |
|---|---|---|
| R54 | `src/session.rs:321`, `src/client/mod.rs:2278` | a window adjust is sent once under half the target is left; `window_size` defaults to 2,097,152. |
| R59 | `src/channels/io/mod.rs:30-44` | dropping the stream from `into_stream` sends `ChannelMsg::Close` for the channel, best effort. |

## tokio

| id | path:lines @1.53.1 | what it shows |
|---|---|---|
| R56 | `src/sync/oneshot.rs:888-947`, `:622`, `:1171`, `:1245` | `Receiver::close` stops further sends, which then fail and return the value from `send`; a value sent before it can still be read with `try_recv`. A receiver dropped without reading drops the value. |
| R57 | `src/sync/mpsc/unbounded.rs:665-670`, `:707`, `CHANGELOG.md:2098` | `UnboundedSender::downgrade` gives a sender that does not keep the channel open; `upgrade` returns `None` once every strong sender is gone. Added in 1.22.0. |

## Specifications

- **draft-ietf-secsh-filexfer-02** — § 3 (framing), § 4 (`SSH_FXP_VERSION` extensions run to the
  end), § 5 (attributes; permissions *"a bit mask of file permissions as defined by posix"*),
  § 6.1 (requests on one file are processed *"in the order in which they are received"*, with the results
  of sending them *"one at a time"*; replies may come in any order),
  § 6.3 (`OPEN` carries attributes), § 6.4 (*"this may return fewer bytes than requested"*), § 6.10
  (`SYMLINK` argument order), § 6.11 (`REALPATH` reply attributes are dummy), § 7 (status codes),
  § 10.1 (v3 added STATUS's message and language tag).
- **RFC 4251 § 5** — an SSH `string` is *"arbitrary length binary string ... allowed to contain
  arbitrary binary data, including null characters and 8-bit characters"*.

## PenTerm

The application this crate was designed in, and its known consumer.

- **Cite it as text, never as a link**: `gh repo view kihyun1998/penterm` does not resolve. The design
  comes from its ADR-0089 ("PenTerm owns its SFTP implementation") and its ticket notes; what the code
  still needs from those records is in the notes here.
- **"PenTerm `2aec7cd40`, 2026-11-06" is one reading of the consumer's side**, from the maintainer's
  local checkout: `src-tauri/Cargo.toml`, its uses of this crate, ADR-0089's amendment and its
  `sftp-transfer` note.
- **"(PenTerm)" after a number** means it was measured in PenTerm's app or suite and has not been
  re-measured here. It is evidence for the rule, not a property of this crate's tests.
- **"An earlier draft" or "an earlier version" in a note** comes from PenTerm's comments. It cannot be
  checked here, unlike the rule it explains.
- **PenTerm keeps its consumer side** — how it opens the channel, how it sanitises a server's STATUS
  message, how it draws a byte filename — in its own `sftp-transfer` note.
