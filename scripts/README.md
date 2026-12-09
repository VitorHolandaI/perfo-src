# `scripts/`

Generators and checks that produce files the release publishes. Nothing here
runs at runtime: the binary and the widget never read these.

## Files

- `third_party_notices.py` — writes `../THIRD_PARTY_NOTICES.md` from the crates
  linked into the release binary. Reads `cargo metadata` and `cargo tree` for
  the dependency set, and the licence files in the local cargo cache for the
  texts. `--check` compares the file on disk against what it would generate and
  exits 1 when they differ, which is how CI notices a dependency change that
  nobody regenerated.

  Scope is the normal dependencies of `x86_64-unknown-linux-musl`, **not**
  everything in `Cargo.lock`. The lock file includes `r-efi` (LGPL) and
  `termina` (MPL), which build only for other targets: listing them would
  describe a binary that does not exist, and in a licensing document an
  over-broad claim is a wrong claim.

  Finding a licence text needs `TEXT_MARKERS`, a phrase per licence, because
  neither filenames nor the SPDX id are reliable. `foldhash` ships Zlib as a
  bare `LICENSE`, and `ryu` ships BSL-1.0 as `LICENSE-BOOST`; neither file
  contains its own SPDX id.

- `verify_bundle.py` — proves a published runtime tree is exactly what its
  `bundle.json` claims, in both directions: every receipt entry matches the file
  on disk by SHA-256, size and mode, and every published file has an entry.
  Takes the tree's root as its one argument and exits 1 listing every fault.

  Two workflows call it, which is why it is a script and not inline Python in
  either. `release.yml` runs it on the clone of the distribution repository
  after the copies and before the commit, so a mismatch fails the release
  instead of reaching a tag. `verify-release.yml` runs it again on the tag that
  was actually published. That second caller checks out the source commit the
  bundle claims, which for releases older than this script does not contain it,
  so the workflow copies the script aside from the dispatched ref first.

  `bundle.json` is the one published file with no entry of its own: it is
  written after the digests and cannot hash itself.

## Usage

```bash
python3 scripts/third_party_notices.py            # regenerate
python3 scripts/third_party_notices.py --check     # CI gate
python3 scripts/verify_bundle.py path/to/tree      # audit a published tree
```

Regenerate the notices whenever `Cargo.lock` changes and commit the result.
`THIRD_PARTY_NOTICES.md` is published by `release.yml`.

Two checks guard the published set, at different moments, and both are needed.
`tests/published_readme.rs` reads `release.yml` and asserts its digest list and
its `cp` allowlist describe the same files, so the drift is caught at commit
time. `verify_bundle.py` asserts the bytes on disk match, so a correct list that
copied the wrong file is caught too. The first one only helps when the suite is
run: `HelperAnswer.qml` was published with no digest because the commit that
added it touched no Rust and the suite was skipped.
