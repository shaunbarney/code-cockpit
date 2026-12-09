# Releasing

Releases are tagged from `main`. Pushing a tag builds binaries and creates the
GitHub release automatically (`.github/workflows/release.yml`). Publishing to
crates.io is a separate, manual step.

## Checklist

1. Make sure `main` is green and up to date.
2. Pick the version ([SemVer](https://semver.org); while pre-1.0, a breaking change
   bumps the minor).
3. In `CHANGELOG.md`, rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD`, add a
   fresh empty `## [Unreleased]` above it, and update the link at the bottom.
4. Bump `version` in `Cargo.toml`, then `cargo build` so `Cargo.lock` follows.
5. Run the checks (see [DEVELOPMENT.md](DEVELOPMENT.md)) and `cargo package --list`
   to confirm only intended files ship.
6. Commit: `chore(release): vX.Y.Z`.
7. Tag and push:

   ```bash
   git tag -a vX.Y.Z -m "vX.Y.Z"
   git push origin main vX.Y.Z
   ```

8. The **Release** workflow checks the tag matches `Cargo.toml`, builds macOS
   (arm64 and x86_64) and Linux (x86_64) binaries, writes SHA-256 checksums, and
   attaches everything to a GitHub release using the matching `CHANGELOG.md`
   section as the notes.
9. Publish the crate (needs a crates.io token; do it once the release is verified):

   ```bash
   cargo publish --dry-run
   cargo publish
   ```

## Notes

- crates.io names are permanent: a published crate can't be renamed or deleted. The
  project was published as `claude-cockpit` and renamed `code-cockpit`; the old
  crate stays where it is and the new one is a separate crate.
- The binary is named `code-cockpit`, so `cargo install code-cockpit` and the
  release archives all give the same command.
- Binaries aren't signed or notarised. On macOS you may need to clear the
  quarantine flag after downloading: `xattr -d com.apple.quarantine code-cockpit`.
