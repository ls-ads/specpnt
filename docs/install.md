# Installing

specpnt is in alpha. It has one release on GitHub,
[`v0.1.0-alpha`](https://github.com/ls-ads/specpnt/releases/tag/v0.1.0-alpha),
a pre-release rebuilt from `main` every time a change passes CI. The files are
replaced each time, so a link to one keeps working, but expect breaking
changes between builds. There will be no other release until a release
candidate.

## From the release

Each archive holds `specpnt` (`specpnt.exe` on Windows), `LICENSE` and
`README.md`:

| System | File |
|---|---|
| Linux, x86-64 | `specpnt-v0.1.0-alpha-linux-x86_64.tar.gz` |
| Linux, ARM | `specpnt-v0.1.0-alpha-linux-arm64.tar.gz` |
| macOS, Apple silicon | `specpnt-v0.1.0-alpha-macos-arm64.tar.gz` |
| macOS, Intel | `specpnt-v0.1.0-alpha-macos-x86_64.tar.gz` |
| Windows, x86-64 | `specpnt-v0.1.0-alpha-windows-x86_64.zip` |
| Windows, ARM | `specpnt-v0.1.0-alpha-windows-arm64.zip` |

The release notes name any system that did not build that time.

Check the download against `SHA256SUMS.txt` in the same release:

```sh
sha256sum --check --ignore-missing SHA256SUMS.txt
```

Nothing is signed yet. Each archive has a GitHub build-provenance attestation:
`gh attestation verify FILE --repo ls-ads/specpnt`.

Unpack the archive and put `specpnt` in a folder on your PATH.

## With Rust

```sh
cargo install --git https://github.com/ls-ads/specpnt --locked
```

## Which build you have

```sh
specpnt --version        # specpnt 0.1.0-alpha (COMMIT DATE)
```

The commit and date tell two alpha builds apart.
