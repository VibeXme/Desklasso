# Decisions made overnight

## General
- **Base version.** The plan names 7.13.2; the repository was already at 7.17.0. v8 builds on 7.17.0, so parts that exist are extended, not written again.
- **Nothing is published.** Pushing to `main` starts a public release. All v8 work stays on the local branch `feat/v8-overnight`.
- **Clippy.** The code had more than 100 findings before v8 (nearly all `unwrap` in tests). The bar is "no new findings", not zero.

## Phase 1: diagnostics
- **One scrubber, in Rust.** Every report goes through `report::finish_report`, also the ones the page builds. A second scrubber in the page would drift from it.
- **All addresses are removed, not only private ones.** A public address identifies a home connection in a public issue just as well.
- **Problems are scrubbed before they are stored**, so nothing private waits in memory for a copy.
- **The Markdown block is a plain `text` fence.** It keeps the columns readable and nothing in it can turn into a link or a mention on GitHub.
- **Windows `--self-test` lists, it does not encode.** Real encoding is measured by `--benchmark` (phase 5).
