# Working on Splice

Splice is a local screenshot tool for macOS and Windows. The prototype's run instructions belong in README.md.

## How work is done here

This project follows the `spacemonkey-*` skills (spacemonkey-start, spacemonkey-review, spacemonkey-address, spacemonkey-done, spacemonkey-issues, spacemonkey-release, spacemonkey-deploy).
They read this table. `spacemonkey-setup` wrote it; change a row by hand when it is wrong.

| | |
|---|---|
| Kind | client app |
| Worktrees | `../splice-work/<slug>` (beside the main checkout), on the branch `work/<slug>` |
| Check before landing | none yet |
| Channels | alpha, beta, stable |
| Version is kept in | the tag |
| Release | push the tag. Nothing builds the release files yet. |
| Deploy | none |
