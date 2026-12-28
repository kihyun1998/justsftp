# File transfer

## What it is

Moving a file's bytes. Reading: `Session::read` at an offset, `ReadFile` pulled by the caller,
`read_file_watched` owning the loop. Writing: `Session::write` at an offset, `WriteFile` pushed into
by the caller, `write_file_watched` owning the loop and asking the caller for each chunk through
`Feed`. `ReadAhead` and `WriteBehind` do the same with several requests outstanding. The results say
how much moved and whether it was the whole file.

## Governing decisions

No record in this repository. The maintainer's decisions and their reasons are on
[#1](https://github.com/kihyun1998/justsftp/issues/1#issuecomment-6677251816) (pipelining) and
[#3](https://github.com/kihyun1998/justsftp/issues/3#issuecomment-6678954862) (closing on drop,
`Closed`), 2026-11-06, and are marked below. Those marked #5 were made on 2026-12-28 for
[#5](https://github.com/kihyun1998/justsftp/issues/5) (finishing an upload in one wait), those
marked #8 on the same day for [#8](https://github.com/kihyun1998/justsftp/issues/8) (the round trip that
asks for the end of a file), and those marked #9 on the same day for
[#9](https://github.com/kihyun1998/justsftp/issues/9) (closing on a server that has stopped answering).

## Design model

- **A short read is normal and is not the end of the file.** The draft says so for device files in
  § 6.4 — *"this may return fewer bytes than requested"* — so a loop that treats
  `data.len() < len` as `EOF` silently truncates the download: the file arrives, opens, and is wrong.
  Only `Ok(None)` is `EOF`, and the offset advances by what arrived, never by what was asked for — a
  loop that advanced by what it asked for would re-read and skip at the same time, and the assembled
  file would be silently corrupt rather than short. `ReadAhead::expect_end`, below, does not relax this:
  a short reply alone is still never the end.
- **A short reply that stops exactly at a size the caller gave is the end** (maintainer, #8:
  `ReadAhead::expect_end`). Asking for the rest costs a round trip on every read whose last
  chunk is not a full one, and either fact alone truncates: a short reply on a server that answers short part
  way, a size on a file that states 0. `next` decides before it returns the chunk, since that is where it
  would ask for the rest, and the following call answers `Ok(None)`. In every other case, no size given
  included, the requests are those sent without it (`an_expected_end_elsewhere_still_asks_for_the_rest`).
  The size is the whole file's, so a resumed read compares its offset, not the bytes it read.
- **The price of a given size is that `Ok(None)` can come before the server's end** (accepted by the
  maintainer, #8, and in the public docs). A file that grew, or a size stated wrong, ends early where a
  short reply happens to stop at that size; no byte before it is missing, and calling `next`
  again reads on. Seen against OpenSSH 9.6p1 by giving 261,120, its longest reply, as the size of a 4 MiB
  file read in chunks of 300,000: it ended there.
- **Decided against for the same round trip** (#8): sending `FSTAT` on every file, since pkg/sftp
  documents servers that delete a file on a stat call while it is open (R63) and an unanswered one would
  hold the file for a whole budget; taking a short reply, or `EOF` at a later offset, as the end; sending
  `CLOSE` behind the `READ` for the rest and reopening if that brings data, which may join two different
  files; and only documenting that a caller may stop at its size, which cuts every grown file and reads a
  size of 0 as an empty one.
- **What a given size saves**: opening, reading and closing, 2026-12-28, this crate against OpenSSH 9.6p1's
  `sftp-server` in WSL2 over a pipe, not through `sshd`, its answers held back 100 ms, chunks of 32 KiB,
  medians of 9, without and with the size. 1,000 bytes: 433 to 434 ms and 323 to 325 at depths 1, 2 and 8.
  100,000 bytes: 756 and 650 at depth 1, 542 and 433 at 2, 479 and 372 at 8. 32,768 bytes, one full
  chunk: no difference. On that server, sizes that were right, 0, one off either way, half and five times
  the file's all gave the same bytes at each depth, as did three `/proc` files, which state 0. So did 600
  reads of a 4 MiB file from random offsets, the size replaced at random between chunks and every early
  `Ok(None)`, 967 of them, read on from.
- **There is no short write, and that is the asymmetry with reading.** `SSH_FXP_WRITE` answers
  `SSH_FXP_STATUS` — it wrote everything or it failed. So the offset advances by exactly what was
  handed over, and there is no partial-progress case to get wrong.
- **The watched loops live here and take `chunk_len` from the caller**
  ([mechanism here, policy in the caller](../invariant/mechanism-here-policy-in-the-caller.md)).
  They are built on `ReadFile`, `WriteFile` and `ReadAhead`, so there is one place each kind of handle is closed and
  one place the offset advances ([every handle is closed](../invariant/every-handle-is-closed.md)).
- **One callback rather than two**, for the reason [listing](listing.md) gives, and the total it
  reports is cumulative.
- **No `Vec<u8>` is returned.** A 4 GB download that had to be assembled in memory before anyone
  could write it would be a size limit disguised as a return type; the bytes go out through the
  callback one chunk at a time, and where they land is the caller's.
- **No `stat` first.** A denominator for a progress bar is the caller's question and costs a round
  trip. Unlike a listing, a file *can* have one — `SSH_FXP_STAT` answers a file's size. A caller who has
  it already, from a listing for one, can hand it to `ReadAhead::expect_end`; the crate still sends none.
- **A zero-length `DATA` reply is not treated as `EOF`, and is not guarded against either.** The
  draft gives it no meaning, so inventing one would be inventing a workaround for a server defect
  nobody has measured. The failure it would produce is a total that stops moving while the caller's
  stop still works on the next chunk — visible and reversible, which is the bar for not writing a
  guard. **The same call is made on the write side**: a caller that answers `Feed::Bytes` with an
  empty vector forever will loop; the loop is bounded by round trips rather than CPU, and the caller
  controls it.
- **`ReadFile` exists for remote to remote.** `read_file_watched` owns its loop, which is right when
  the destination is passive — a local file, a progress bar. It cannot serve a remote-to-remote copy,
  where the far side's `write_file_watched` wants to own a loop too and neither can yield. Pulling is
  the shape that lets one drive the other. Prefer the watched loop wherever the destination is
  passive.
- **`WriteFile` exists for an asynchronous source.** `write_file_watched` pulls through a
  **synchronous** `Feed`, which is enough when the source is a local file and not when the source must
  `await` — a remote-to-remote copy awaits the far side's read inside the loop. Pushing is the shape
  that lets an async source drive an async sink.
- **`close` reports; `OpenHandle` guarantees.** Each open type holds an `OpenHandle`, whose `Drop` queues
  one `CLOSE` unless one was queued already ([every handle is closed](../invariant/every-handle-is-closed.md)).
  `OpenHandle::close` sends it on its first poll and then waits, so one dropped while waiting has sent it and
  one never polled leaves it to `Drop`.
  Against OpenSSH 9.6, 2026-11-06, dropping an open file was refused at drop 10,237 before that (limit
  stated 10,235), and not in 12,000 after it.
- **`write_file` creates and truncates.** Opening without `TRUNCATE` leaves the tail of a longer
  previous file behind — a corrupt destination that reports success: every write returns `Ok` and the
  file is simply too long, and nothing downstream can notice.
- **`overwrite_file` is `WRITE | TRUNCATE` without `CREATE`**, so a missing file is refused
  (`NoSuchFile`) rather than made. It is the in-place save of a file being edited — the same inode,
  so owner and permissions stay. The draft (§ 6.3) requires `CREATE` whenever `TRUNCATE` is set;
  OpenSSH's server maps each flag to its own `open(2)` flag (R45), so it works there.
- **`write_file_from` resumes, and leaves out both `TRUNCATE` and `APPEND`.** Truncating is right for
  an ordinary copy and exactly wrong for a resume, where the bytes already there are the point.
  `APPEND` is left out too: under it the server ignores each write's offset and puts the data at the
  current end, so a resume that is wrong about the offset would still land bytes somewhere and report
  success. Writing at an explicit offset means a wrong offset writes to the wrong place *visibly*.
  The caller owes the invariant this cannot check — the bytes already at the destination are a
  correct prefix of the source — and nothing on the wire can confirm it. `write_file_behind_from` opens
  the same way, and counts everything before `offset` as acknowledged from the start.
- **`read_file_from` starts partway in**, for resume: `SSH_FXP_READ` carries the offset, so this only
  decides where the first read points. An offset past the end is not an error here: the server answers
  the first read with `EOF`, which reads as an empty file, and whether that is sensible is the caller's
  to judge.
- **`Session::write` refuses data above the server's stated write bound**
  ([transfer lengths](transfer-lengths.md)).
- **An empty file is `OPEN` then one `READ` answering `EOF`**; the callback is never invoked, so a
  caller's "finished" signal must not depend on the first chunk.
- **`ReadFile` and `WriteFile` are the shape the known consumer drives.** PenTerm's transfer engine
  holds them across its own loop, and its drag-out reader calls `open_file` and `Session::read`
  directly (`explorer_transfer/engine.rs`, `explorer_drag_out/remote.rs`, PenTerm `2aec7cd40`,
  2026-11-06), so their signatures carry a caller who is not in this repository.
- **A transfer's rate is bound by the round trip, and depth lifts it until the channel window stops
  it.** Measured once, in MB/s, on the path and conditions in
  [#1's result](https://github.com/kihyun1998/justsftp/issues/1#issuecomment-6677251816): at RTT 30 ms
  one request at a time moves 7.7 down and 7.6 up, OpenSSH's `sftp` 37.0 and 38.3, and concurrent
  `Session::read` and `Session::write` reach 33.4 and 58.4. No short read occurred, so that path was
  not exercised. See [transfer lengths](transfer-lengths.md) for what sets the ceiling.
- **Pipelining goes in new public types beside `ReadFile` and `WriteFile`** (maintainer, 2026-11-06).
  The crate owns offsets, reassembly and failure position; the caller passes the depth. Decided against
  a depth on the existing types, where `write` would mean "done" or "queued" by how the file was opened
  and `next(len)` does not fit read-ahead, and against leaving it to callers, each of whom would then
  own reassembly and a contiguous acknowledged offset. Names and the read's watched loop are the
  maintainer's too (2026-11-06); `WriteBehind` has no watched loop, as nothing known would call it.
- **Waiting on the front of the queue is the design.** Replies that land early stay in their channels,
  so there is no reassembly buffer. Memory is `depth` chunks from a server that answers what was asked
  and `depth × max_inbound_packet` from one that does not, since a reply's length is judged at the
  front. It settles the rest: bytes leave in
  file order, `EOF` counts only when it is the front's, a failure is reported after every byte before
  it, and each clock is the time since the last reply. OpenSSH writes at each reply's offset instead
  and tracks a contiguous one (R50), which this crate's in-order callback cannot do.
- **`next` sends only when called.** Calling again after a failure or `Ok(None)` asks again from
  `offset`, the contract `ReadFile::next` already has, so a retry needs no reopening
  unless the caller wants one. A stop therefore sends no further `READ`.
- **A `READ` that cannot be sent does not cost the bytes already on their way.** `ReadAhead::fill` reports a
  failed send only with nothing outstanding; with something outstanding it leaves the send for a later
  `next`, so what was asked before is still handed over. Where the rest of a short reply cannot be sent
  (`ask_for_the_rest` answers `false`), `next` still hands over the chunk and gives up what is queued, which
  starts past the gap, so the following call asks again from `offset`.
- **At the end, what is still due is kept until a later `next` reads on**, at `EOF` and at the expected end
  alike, so a `close` takes each reply on its own clock (`closing_after_eof_gives_each_reply_its_own_budget`,
  `closing_at_the_expected_end_gives_each_reply_its_own_budget`). Given up at `EOF`, as it was before, it was
  all charged to `CLOSE`'s one budget, and a slow link made `close` report `Timeout` with every byte handed
  over. Reading on has to give it up, after `Ok(None)` or because the size was changed: what is queued starts
  past `offset`, so it would land in the wrong place (`asking_again_after_eof_asks_from_there`,
  `a_new_expected_end_after_the_last_chunk_reads_on`). A caller who sees `Ok(None)` and does
  neither holds them, counted in `Session::in_flight`, until their replies arrive or the `ReadAhead` is
  dropped.
- **A failure still gives up what is due at once**, so a `close` after one can report a false `Timeout` on a
  slow link. Keeping it would cost a caller whose server went silent a second budget: with a 3 s budget and
  two `READ`s still due, against the fake server on 2026-12-28, `close` took 6 s instead of 3 where nothing
  came after a `STATUS` of `FAILURE` or after a `Timeout`. At `EOF` that same price is paid.
- **`ReadAhead::close` sends `CLOSE` behind the `READ`s still due, then takes the replies in order, on
  the front's clock** ([#6](https://github.com/kihyun1998/justsftp/issues/6);
  `close_goes_out_behind_the_reads_still_due`). A server answering in order puts `CLOSE`'s reply behind
  theirs, so waiting on that reply alone charges all of them to one budget: a stop on a slow link came
  back `Timeout`, losing `Download::stopped` (`a_stop_on_a_slow_link_still_says_it_stopped`). A `READ`
  reply that does not come in time ends the wait for the rest
  (`closing_on_silent_reads_waits_for_one_budget`), and `CLOSE`'s own reply is then waited for,
  so closing on a silent server takes at most two budgets, at any depth. `WriteBehind` waits for nothing
  more there, below, but its result is settled by then, and here `CLOSE`'s reply is the whole result
  (maintainer, #9): with the wait cut, on a prototype, a server answering 1.5 s late against a 1 s budget
  gave `Timeout` where it gives `Ok` now, which would lose `Download::stopped`. It rests on § 6.1, as
  `WriteBehind` does, below.
- **That order saves a round trip only at a stop with `READ`s still due.** After a failure `next` has given up
  what was due, so `close` waits for `CLOSE` alone; after `EOF` it takes what is due first, which a server
  answering in order sends ahead of `CLOSE`'s reply anyway: against the server and delay below, files of 0,
  1,000 and 100,000 bytes at depths 1, 2, 8 and 32 closed in 107 to 108 ms with the replies kept and with them
  given up. Measured 2026-12-28 on a prototype of this
  order against `fce20c5`, OpenSSH 9.6p1's `sftp-server` in WSL2 over a pipe, not through `sshd`, its
  answers held back 100 ms, chunks of 32 KiB, medians of 9: `close` after a stop four chunks into a 4 MiB
  file took 217, 218 and 215 ms before and 109, 108 and 108 after at depths 2, 8 and 32; at depth 1, and
  after the end at every depth, 108 to 109 both ways. The final code, through a second harness on the same
  server, took 107 to 108 after a stop at depths 1, 2, 8 and 32, and 2,000 stops at depth 8 on one session
  all reported `stopped`, against a server that had refused a 37th open file. A real link, and a server
  answering out of order, were not measured.
- **`ReadAhead` refuses a reply longer than asked** (`TooLong`), since it would overlap the next offset;
  `ReadFile` still accepts one, below. A zero-length reply is handed over as an empty chunk and asked
  again, the rule the loops above already follow; OpenSSH ends on a second one (R48). That holds at the
  expected end too: it brings no byte that reached the size, so a size of 0 never ends a file.
- **No ramp.** The first `next` sends `depth` requests, where OpenSSH starts at one and adds per reply
  (R47): a small file costs extra requests and no extra round trip, and nothing has measured that as a
  problem. Nor does a short reply shrink later requests (R49): the caller fixed the chunk.
- **A failed `WriteBehind` stays failed.** Bytes past `acknowledged` were given to it and are not held,
  so accepting another write could only continue from the wrong place. It gives up the replies still
  due, which cannot move the contiguous offset, where OpenSSH takes them (R51). Every later call repeats the failure (`Error::repeated`, as `Error` cannot be
  `Clone`) and `close` still closes. A refusal for
  length sends nothing and is not a failure. It does not truncate: on a dead link it could not, and it
  would change a server's file unasked (maintainer, 2026-11-06). `depth` is `NonZeroUsize` and a read's
  `chunk_len` is `NonZeroU32`, so no check is needed for a queue that could never be sent or a read that
  could never advance.
- **`WriteBehind` finishes in one wait** (maintainer, #5: both `close` and `close_with`, rather than
  `close_with` alone). `close_with` queues `FSETSTAT` and `CLOSE` behind the outstanding writes on its
  first poll, with no await between them, then takes the replies in that order, each on its own clock,
  until a write times out, below. `close` is `close_with` with an empty update. It rests on § 6.1: requests
  on one file have the results they would have sent one at a time, so a refused write is still learned
  from its own reply, and times set before `CLOSE` stay. OpenSSH's server handles one packet at a time
  (R60); its client sends the same requests and waits for each (R62).
- **The update has an outcome of its own, `Closed::attributes`** (maintainer, #5), so a caller can treat
  refused times as harmless. It is `None` when nothing was asked for or the update was left out, and an
  `Err` when this client could not send it, since `None` beside an `Ok` result would hide that.
- **No update goes out once a write is known to have failed** (maintainer, #5): a partial file should not
  carry the source's times. *Known* is a failure already reported, or one whose reply has landed with
  every reply before it. A write refused later cannot be caught, and the server then applies the update to
  the partial file; the public docs say so.
- **After the server refuses a write, the update's outcome can be a false `Timeout` or `WriteTimeout`.** The
  replies still due are given up, above, so the update's clock also counts the writes ahead of it. `CLOSE`'s
  clock did so before #5 too, where the write's failure comes first in `result` and hides it.
- **Once a write has failed with `Timeout` or `WriteTimeout`, `close_with` waits for nothing more**
  (maintainer, #9), whether that was during the close or before it. `result` is settled by then, so what is
  given up is the update's true outcome on a server that answers late; one more budget shared by both
  replies was decided against for that reason. A sent update whose reply has already landed is reported
  from it (`an_update_answered_ahead_of_a_silent_write_is_still_reported`); without one, `attributes`
  repeats the write's error, since `None` would say the update was not sent. `ReadAhead::close` differs,
  above.
- **What that saves**, 2026-12-28, budgets of 3 s for a reply and 5 s for a write, before and after:

  | Closing on a server that does not answer | Fake server, paused time | OpenSSH 9.6p1 |
  |---|---|---|
  | One write and an update | 9 s, 3 s | 9.0 s, 3.0 s |
  | No update | 6 s, 3 s | 6.0 s, 3.0 s |
  | After a `flush` that had timed out | 3 s, none | 3.0 s, none |
  | A stream that takes no bytes, with an update | 15 s, 5 s | not measured |

  OpenSSH's `sftp-server` ran in WSL2 over a pipe, not through `sshd`, stopped with `SIGSTOP` before the
  write, one run each. Once it was let go on, every write had landed, the file was no longer open, and the
  update reported as `Timeout` had been applied.
- **Two failures do not cut that wait** (maintainer, #9). A write the server refused, since a server that
  refuses is answering (`after_a_refused_write_the_replies_behind_it_are_still_waited_for`). And a timeout of
  the update alone, with every write acknowledged, since `result` is not settled then, and a slow server
  would turn a complete upload into `Timeout`
  (`an_unanswered_update_alone_leaves_the_close_its_own_budget`).
- **Dropping either `close` does not leak, and no timeout is built in** (#3). Once polled, both have sent
  `CLOSE`; for one never polled, `OpenHandle`'s `Drop` sends it. On `WriteBehind`
  a drop does lose `Closed` and with it the resume point. A caller needing both bounds `flush`, reads
  `acknowledged` and drops the value; calling `close` afterwards would wait for the same writes again.
  Whether that is enough was not decided.
- **`WriteBehind::close` returns `Closed`, not a `Result`** (maintainer, 2026-11-06,
  [#3](https://github.com/kihyun1998/justsftp/issues/3#issuecomment-6678954862)). It consumes the value, so
  a failure reported any other way would take the resume point with it. The other `close`s keep
  `Result<()>`, as `ReadAhead` has no resume point beyond `offset`.
- **Against OpenSSH 9.6 through a relay at RTT 30 ms and 1 Gbit/s**, measured 2026-11-06 on the final
  code, median MB/s of 3 runs: `ReadAhead` 7.8 at depth 1, 30.5 at 4, 33.7 at 8, 33.7 at 16, and 106.6 at
  64 with a 16 MiB window; `WriteBehind` 7.7, 30.5, 57.9, 50.7, where depth 16 ranged from 47.2 to 60.8.
  Every file matched byte for byte, including 320 real short replies from asking above what
  `sftp-server` hands out at once. Cutting the link mid-upload six times left a correct prefix up to
  `acknowledged`, with the file longer than it and, since writes reached that server in order, no hole.
- **Finishing a one-write file with its times took 108 ms against 326 ms one request after another**, at
  RTT 100 ms: medians of 9, from the write to the last reply, 2026-12-28, this crate against OpenSSH
  9.6p1's `sftp-server` in WSL2 over a pipe, not through `sshd`, its answers held back 100 ms. Without
  the delay, four 32 KiB writes, the update and `CLOSE` left the right bytes and the mtime asked for;
  a refused `chown` was in `attributes` alone; writes to `/dev/full` were in `result`; and 12,000 files
  opened and finished on one session, past its stated limit of 10,235 handles.
- **Asking above the server's length looked slower with no delay, on two runs each**: 8 requests moved
  104 and 269 MB/s against 402 and 591 at the length it states. Too few runs to say by how much, or
  whether at all, given the next item.
- **A deep upload was not found to be slower.** With no delay, 5 runs per depth from 1 to 64, the medians
  show no trend (107 to 179 MB/s) and single runs range from 61 to 563; OpenSSH's `sftp` at the same depth
  and chunk varies the same way. An earlier two-run difference was noise on this path, and a small
  effect is not excluded ([#2](https://github.com/kihyun1998/justsftp/issues/2#issuecomment-6678676352)).

## Code

- `src/client.rs` — `OpenHandle`, `Download`, `Session::read`, `Session::read_file`, `Session::read_file_from`,
  `Session::read_file_watched`, `ReadFile` (`next`, `server_read_len`, `close`), `WriteFile`
  (`write`, `written`, `close`), `Feed`, `Upload`, `Session::write_file`,
  `Session::overwrite_file`, `Session::write_file_from`, `Session::write_file_watched`,
  `Session::write`
- `src/pipeline.rs` — `ReadAhead` (`next`, `expect_end`, `offset`, `close`, `fill`, `ask_for_the_rest`),
  `WriteBehind` (`write`, `flush`, `acknowledged`, `offset`, `max_chunk`, `close`, `close_with`, `settle_finished`,
  `settle_oldest`, `settle`), `Closed`, `Session::read_file_ahead`,
  `Session::read_file_ahead_from`, `Session::read_file_ahead_watched`, `Session::write_file_behind`,
  `Session::write_file_behind_from`
- `tests/download.rs`, `tests/upload.rs`, `tests/pipelined.rs`, `tests/dropping.rs`

## Reference behaviour

- OpenSSH's `sftp_download` and `sftp_upload` keep many requests outstanding, track a contiguous offset
  apart from the highest one, re-request the rest of a short reply and end on a reply longer than asked
  (R46 to R51). `russh-sftp` pipelines writes only (R53). Each was read for
  [#1](https://github.com/kihyun1998/justsftp/issues/1). The refusal of a reply longer than asked and
  the contiguous offset follow OpenSSH; the front-of-queue wait does not, and writes are shaped like
  `russh-sftp`'s oldest-ack wait, with clocks it does not have. A drop queuing `CLOSE` is `russh-sftp`'s
  too (R55).
- On the end of a file, read for [#8](https://github.com/kihyun1998/justsftp/issues/8): OpenSSH asks for the
  rest of every short reply and ends on `EOF` (R49, R66). pkg/sftp does not ask for the rest of a regular
  file over one packet, and goes on to the next offset (R64). paramiko's `prefetch` takes the size from the
  caller, as `expect_end` does, and asks only up to it (R65).

## Cross-cutting invariants

- [Every handle is closed](../invariant/every-handle-is-closed.md)
- [A stopped result says so](../invariant/a-stopped-result-says-so.md)
- [Mechanism here, policy in the caller](../invariant/mechanism-here-policy-in-the-caller.md)

## Blast radius

- [Transfer lengths](transfer-lengths.md) — a caller splits by `max_read_len` and `max_chunk`, and
  `write` is refused above them; a loop that stopped asking for these lengths would have its full
  chunks refused or misjudged.
- [Listing](listing.md) — the watched loops share one promise about stopping and closing; a change to
  one leaves the other promising the old one.
- [Request pairing](request-pairing.md) — `ReadFile` and `WriteFile` keep one request in flight because
  each call awaits `Session::request`; `ReadAhead` and `WriteBehind` hold `Sent`s, so that note's
  cancellation and clock rules are what keeps their queues correct.
- [Errors](errors.md) — both loops read `StatusCode::Eof` as the end, and `written` counts what
  `expect_ok` accepted.
- [Verification](verification.md) — `download.rs` and `upload.rs` servers read and answer one frame at
  a time, so they assert order a different request shape would not keep.
- [Package](package-and-release.md) — these signatures are public and PenTerm drives them from outside
  this repository's CI, and the README and crate docs state how many requests a call keeps in flight;
  a change here can be a breaking one and can falsify those sentences.

## Known holes / open

- **What a ramp would save on many small files is unmeasured**, and so is whether shrinking requests
  would recover what a server short on every request costs at a real RTT.
- **`read_file_ahead_watched`, `ReadFile` and `read_file_watched` take no size** and still ask for the rest.
- **`close` has no overall deadline of its own.** A server answering just inside each budget can hold it
  for the two budgets once per request still due, `CLOSE` and an update included; a caller bounds it from
  outside.
- **A length of 0 is still accepted on the older paths.** `ReadAhead`'s `chunk_len` is a `NonZeroU32`, but
  `read_file_watched` and `ReadFile::next` take a `u32`: answered with `EOF`, 0 reports a complete empty
  file, and answered with empty `DATA`, empty chunks forever. Changing them is a breaking change.
- **Resuming from a destination's size is not safe after a `WriteBehind` failure.** A write failing at k
  with k+1 accepted leaves a hole, and that caller reads it as a correct prefix. PenTerm resumes this way
  (`resume_verdict` in `explorer_transfer/engine.rs`, PenTerm `2aec7cd40`, 2026-11-06), so moving it to
  this type also means resuming from `acknowledged`. A cut link left none, measured above; a failure
  from the server itself, a full disk for one, has not been measured.
- **`chunk_len` is fixed at open, before a sink exists.** PenTerm's `copy_file` opens the source first
  and takes the chunk from the sink's handle (`max_chunk`), so a remote-to-remote copy through
  `ReadAhead` cannot size the chunk for its sink without opening it first, which truncates a destination
  before the source is known readable. `ReadFile` remains the shape for that case.
- **`ReadAhead` promises file order, and a device file that ignores offsets cannot keep it.** OpenSSH
  refuses a non-regular source (`sftp-client.c:1651-1655`, at 102bee7); this crate does not `stat` first.
  No such server was tried.
- **Zero-length `DATA` and an endless empty `Feed::Bytes`** are unguarded on purpose, above.
- **A `DATA` reply longer than was asked for is accepted.** `Session::read` does not compare it with
  `len`, and `ReadFile::next` advances the offset by what arrived. The inbound ceiling is the only
  bound. Found by reading `Session::read`; no server is known to do this. `ReadAhead` refuses one, and
  OpenSSH ends the transfer on it (R48).
- **`overwrite_file` against a server that enforces § 6.3** is unmeasured; such a server may refuse
  `TRUNCATE` without `CREATE`.
