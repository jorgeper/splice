# Working on Splice

Splice is a local screenshot tool for macOS and Windows. The prototype's run instructions belong in README.md.

## How work is done here

This project follows the `spacemonkey-*` skills (spacemonkey-start, spacemonkey-review, spacemonkey-address, spacemonkey-done, spacemonkey-issues, spacemonkey-release, spacemonkey-deploy).
They read this table. `spacemonkey-setup` wrote it; change a row by hand when it is wrong.

| | |
|---|---|
| Kind | client app |
| Worktrees | `../../src-worktrees/splice/<slug>` (beside the folder the clones are in), on the branch `work/<slug>` |
| After making a worktree | `bun install --frozen-lockfile` |
| Check before landing | `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, then `cargo test --locked` |
| Try a change | On macOS, build and open the signed development bundle as described in README.md. On Windows, use `cargo run --locked`. |
| Channels | alpha, beta, stable |
| Version is kept in | the tag, Cargo.toml and tauri.conf.json |
| Release | push the tag. The `release` workflow builds `Splice_<X.Y.Z>_x64-setup.exe` and `Splice_<X.Y.Z>_aarch64.dmg` and publishes them on the tag's GitHub release. |
| Deploy | none |
