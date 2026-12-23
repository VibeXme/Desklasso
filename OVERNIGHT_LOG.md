# Overnight log

## Baseline (7.17.0)
- `cargo test --lib`: 484 passed, 4 failed, 21 ignored while the PC was busy. All four passed when run alone; they measure timing.
- `cargo clippy`: more than 100 findings, nearly all `unwrap` in tests.
- `tsc`, page tests, page build and the Linux and Android type checks: clean.

## Phase 1: diagnostics
- `report.rs` tests: 4 of 4. Page diagnostics tests: 3 of 3. `tsc` clean. Linux type check clean.
- `vmax.exe --self-test` run on Windows 11: names both graphics cards, NVENC and AMF encoders, exit 0.
- **Needs Linux:** `--self-test` and "Copy diagnostics" on a real Wayland and X11 desktop.
