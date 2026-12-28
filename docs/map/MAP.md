# MAP — justsftp

<!-- grill-map build stamp: a89807d -->
<!-- grill-map synced at: c713019 (2026-11-06) -->

What the crate does, indexed by behaviour. It answers two questions:

| Question | Open |
|---|---|
| **If I touch this, what else moves?** | the territory note for what you are touching, then its `## Blast radius` — read it as a **checklist**. Opening a listed territory and finding nothing to do is a correct outcome; not opening it is the failure this layer exists to prevent. Then its `## Cross-cutting invariants`, the same way |
| **What is this derived from?** | the same note's `## Governing decisions` (who decided) and `## Reference behaviour` (what it was checked against), and the rows it names in [reference](reference.md). A `**None.**` there is the answer, not an omission |

Notes are written in English.

## The crate in one paragraph

justsftp is an SFTP v3 client over any async byte stream. It opens a session (handshake, version gate,
limits query), pairs each request with its reply through a reader task and a writer task on two
clocks, encodes packets with a hand-rolled cursor, keeps attributes as a read-only type and an update
type, and offers verbs: listing, whole-file transfer (pull, push, watched loops, resume, several
requests outstanding) and path verbs. The caller sizes chunks within lengths the crate reports and
chooses any depth. It ships to crates.io from a tag, and
its known consumer is PenTerm. **The largest gap is that no test runs against a real server**: every
server in the repository is a fixture ([verification](territory/verification.md)).

Before you rely on, write or check a PenTerm citation, a number marked "(PenTerm)", or an *"earlier
draft"* in a note, read [reference § PenTerm](reference.md#penterm).

## Measured

Commands, not numbers: a number stored here competes with the tree that produces it.

```sh
grep -c '^pub use' src/lib.rs                       # the public surface, by re-export line
ls docs/adr 2>/dev/null | wc -l                     # records governing it (none: no docs/adr/)
wc -l src/*.rs | sort -rn                           # where the code's mass sits
grep -rn 'docs/map/' src tests                      # source comments citing a note by path
cargo test 2>&1 | grep '^test result'               # the suite, per target
```

## How this is read and written

`CLAUDE.md` § Map says when to read and write, and § Comments what goes in a note. Here:

- **Promotion** — the shared assumptions to ask about at the first fix are few and nameable:
  *does this code read a length or a count from the wire? does it hold a server handle? does it
  decide something a caller should?* If yes, the fact goes in an invariant note before the fix lands.
- **Upstream facts go in [reference](reference.md)**, one row each, pinned to a version; a note or a
  comment names the row id rather than a file and line.

## Conventions

- **Empty sections stay**, and `**None.**` is the sentinel. It marks different holes — nobody
  decided, nobody checked against a reference, nothing is open — so every query for it names its
  heading:

  ```sh
  grep -lzP '## Governing decisions\r?\n\r?\n\*\*None\.\*\*' docs/map/territory/*.md
  grep -lzP '## Reference behaviour\r?\n\r?\n\*\*None\.\*\*' docs/map/territory/*.md
  ls docs/map/territory/ docs/map/invariant/        # what exists; the folder is the roster
  ```

- **Territories overlap.** A fact that holds in several is an invariant note, not a copy.
- **Symbols, never line numbers** — except in [reference](reference.md), where each line number is
  pinned to a named version.
- **Plain relative markdown links.**
- **Published docs carry no map paths**, and no comment is only a path: the note's `## Code` names the
  symbol ([package](territory/package-and-release.md)).
- **Provenance.** A claim names its evidence: a symbol, a test, a reference row, a commit, or a source
  with its date.

## What this map cannot answer

- **Consumer behaviour.** What a caller does with a byte name, a status message or a stopped result
  is the caller's; a note here says where the crate stops.
- **Which file or issue depends on what.** Source files and issues are text inside notes, not nodes.

## Scope

**Complete for `src/`, `tests/`, and the package and CI surface.** Every file is named under some
note's `## Code`. `docs/` is outside it. Open work is in the notes it would bite, as `Tracked:` lines.

The territories:
[wire cursor](territory/wire-cursor.md) · [packets](territory/packets.md) ·
[file attributes](territory/file-attributes.md) · [errors](territory/errors.md) ·
[request pairing](territory/request-pairing.md) · [session lifetime](territory/session-lifetime.md) ·
[transfer lengths](territory/transfer-lengths.md) · [listing](territory/listing.md) ·
[file transfer](territory/file-transfer.md) · [path verbs](territory/path-verbs.md) ·
[verification](territory/verification.md) · [package](territory/package-and-release.md) ·
[release](territory/release.md).

The invariants: [paths are bytes](invariant/paths-are-bytes.md) ·
[the far end sizes nothing](invariant/the-far-end-sizes-nothing.md) ·
[every handle is closed](invariant/every-handle-is-closed.md) ·
[a stopped result says so](invariant/a-stopped-result-says-so.md) ·
[mechanism here, policy in the caller](invariant/mechanism-here-policy-in-the-caller.md).

**What an absent note means.** A new file under `src/` either belongs to a territory above — add it
to that note's `## Code` — or it is a new thing the crate does, and then a note is owed in the same
change, written from the code as it then stands.
