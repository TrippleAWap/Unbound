# Agent / contributor rules

- Read PLAN.md first. Hard rules in §1 are non-negotiable (no Unity in product code).
- Keep the dev PC responsive (PLAN §8): don't raise `jobs`, don't run Unity outside
  `tools/unity-ref`, gate GPU tests behind `--features gpu-tests`.
- Add a dependency only in the phase that needs it; note it in the PR.
- Checks: `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`, `cargo test --workspace`.
- Commits: `<area>: <Imperative summary>`, e.g. `unity-format: Add UnityFS header reader`.
