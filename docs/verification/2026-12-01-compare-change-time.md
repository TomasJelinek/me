# Comparison change-time recovery (COMPARE-02)

Recorded on 1 December 2026. Image and byte (Hex) comparisons reported a compared file
as changed when endpoint protection moved its change time (NTFS ChangeTime) shortly after
the file was written; text comparisons already recovered. The comparator now recovers
the same way for every comparison, by re-reading the bytes it used
([file comparison](../developer/file-comparison.md)). The change is part of 0.7.1: the
first candidate, `a7bd55dc`, was withdrawn before publication to include it.

## Reproduction

On the 0.7.1 release candidate `a7bd55dc`, Windows 11 x64 with endpoint protection, the
full Windows acceptance run (`20261201-162315`, four scenarios at a time) failed
`viewers_compare` once, with 113 passed:

- the image comparison never showed its verdict; the dialog read "Compared file changed:
  Captured native content changed.";
- run alone three times, it passed, failed and passed; the failed run timed out waiting
  for the verdict with the status "Left image: Native file changed after capture", a
  decoder read that failed while the change time moved.

The scenario writes its image fixtures just before comparing them. The failure is the
backlog's documented limit COMPARE-02, whose trigger was "a report of a false 'changed'
in an image or byte comparison".

## Change

`midnight-compare-engine` reads both sides through `ComparedSource`
(`src/revalidation.rs`), which keeps a SHA-256 witness of every range read by text,
byte-scan, visible-row, whole-input and image-decoder reads. On a failed read or
revalidation it takes a fresh capture of the path; when only the change time moved, it
reads every witnessed range from that capture and adopts it only if each holds the same
bytes. The source keeps its first capture's length, revision bytes and revision ID, so
the byte scan, whole-input verification and the image sessions continue instead of
restarting. The earlier text-only recovery (decoded-text comparison, a restarted Hex
scan and whole-input verification) is replaced by it. `sha2` 0.10.9, already in the
application's dependency tree, is now also a dependency of `midnight-compare-engine`;
no crate was added to the lock file.

## Tests

| Check | Windows 11 x64 | Ubuntu 26.04 (WSL 2, ext4) |
| --- | --- | --- |
| `cargo test -p midnight-compare-engine --lib` | 193 passed, 4 ignored | 193 passed, 4 ignored |
| `cargo clippy -p midnight-compare-engine --all-targets --locked -- -D warnings` | no findings | not run |
| `cargo fmt` (the crate) | applied | — |
| `scripts/check-source-size.ps1` | passed | — |

The Linux run applied the change to `a7bd55dc` in a separate worktree. The new
`revalidation` tests cover a drift whose witnessed bytes are unchanged (adopted; the
first capture's version and length are kept), a changed byte in a witnessed range, an
identity, length or write-time change (reported without a content read), a source
without a re-capture, a cancelled recovery, the limit of four recoveries, one range read
twice with different bytes, a byte scan that continues across a recovery, and a real
permission change that moves only the change time (the read-only attribute on Windows,
the mode on Linux).

## Acceptance

`viewers_compare` with the change (the working tree of `1f7a8644`), alone, full scale,
on the same Windows machine and with the release candidate's plugin packages: 6 of 6
passed (runs `20261201-170125` to `20261201-170351`, 18–21 s each), where the candidate
failed 1 of 3. The scenario does not report whether a recovery took place, so these runs
show that the comparison no longer fails here, not how often the change time moved; the
recovery itself is proven by the unit tests above.

Not verified: `viewers_compare` on Linux with the change, and a whole-suite run.
