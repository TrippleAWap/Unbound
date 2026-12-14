# unity-ref (dev only)

Generates reference fixtures (bundles, Avatar assets, shader blobs, screenshots) from Unity
so tests can diff our output against it. **Never invoked by product code or `cargo test`.**

Run rules (enforced by the runner script when written):
- `-batchmode -nographics -quit`, one Unity instance at a time
- BelowNormal process priority, memory cap (job object), hard timeout
- Output goes to `fixtures/` (large files gitignored)
