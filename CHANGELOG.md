# Changelog

## Unreleased

- `WriteBehind::close` and `close_with` wait for no further reply once a write has failed with `Timeout` or
  `WriteTimeout`. They used to give the attribute update's reply and `CLOSE`'s a full budget each, so on a
  server that had stopped answering one file could take three timeouts to fail. An update whose reply had
  not arrived by then is in `Closed::attributes` with the write's error, though the server may apply it.

## 0.3.1

- `ReadAhead::close` sends `CLOSE` behind the reads still outstanding instead of after their replies, so
  stopping part way, `read_file_ahead_watched`'s stop included, waits one round trip less.
- `ReadAhead::expect_end` takes the file's size from the caller. A short chunk that stops exactly there is
  then the last one, so reading a file whose size is not a multiple of the chunk length takes one round
  trip less. A file that has grown since can end at the old size. Without the call nothing changes.
- `ReadAhead::close` after the end of the file, `read_file_ahead_watched`'s included, gives each reply
  still due its own `request_timeout`. It used to charge them all to `CLOSE`'s, so a slow link could make
  it report `Timeout` though every byte had arrived.

## 0.3.0

- **Breaking:** `Closed` has a new public field, `attributes`. Code that builds a `Closed` or matches it
  without `..` needs it.
- `WriteBehind::close_with` changes a file's attributes, its times for one, as it closes it. The update
  goes by handle, and its outcome is in `Closed::attributes`, apart from `Closed::result`.
- `WriteBehind::close` sends `CLOSE` behind the writes still outstanding instead of after their replies,
  so finishing a file waits one round trip less.

## 0.2.0

- `ReadAhead` and `WriteBehind` keep up to a caller-chosen depth of requests outstanding on one file,
  through `read_file_ahead`, `read_file_ahead_from`, `read_file_ahead_watched`, `write_file_behind` and
  `write_file_behind_from`. Bytes are handed over in file order. `WriteBehind::close` returns `Closed`,
  whose `acknowledged` is the offset to resume from after a failure.
- A `STATUS` of `EOF` answering a write, or any verb other than a read or a walk, is now
  `Error::Status`, not success.
- A request racing the end of the session now reports the cause rather than timing out.
- Dropping a `ReadFile` or `WriteFile` without closing it, or the future of a watched loop or a directory
  walk, now sends `CLOSE`. It used to panic in a debug build and leak the server handle in a release
  build. `close` still reports the result; a drop cannot.
- An `OPEN` or `OPENDIR` whose caller has gone, by a dropped future, `Timeout` or `WriteTimeout`, now has
  its handle closed when the reply arrives. It used to stay open on the server until the session ended.
- `tokio` 1.22 or later is required.
- `tokio`'s `macros` feature is no longer enabled by this crate.

## 0.1.0

First release. An SFTP v3 client over any `AsyncRead + AsyncWrite + Unpin + Send` stream:

- every path, filename, handle and extension name is `Vec<u8>`, sent back unchanged;
- listing (`list_dir`, `list_dir_watched`), reading (`read_file_watched`, `ReadFile`), writing
  (`write_file_watched`, `WriteFile`, `overwrite_file`, `write_file_from`), and `stat`, `lstat`,
  `fstat`, `set_stat`, `remove`, `rename`, `mkdir`, `rmdir`, `read_link`, `real_path`;
- `limits@openssh.com` asked at open, lowering read and write lengths;
- separate write and reply timeouts, cancel-safe requests.
