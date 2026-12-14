# Tern panel experiment

This is a local test of one panel on a networked Tulip. A streamed, original Tern 06 supplies the crown profile. The first proof uses the donor's triangles. It changes the heights and packed normals in the hood region and leaves the paint, UVs and other attributes in place. One test exaggerates the lift to make the result visible from the side.

**What was observed.** In a cold, ray-tracing-off trial, a driver and a separate headless client each verified 381,799 asset bytes. The loader flagged three complete pairs as placed data. The player changed 442, 192 and 33 positions in those pairs. A negative control with a different triangle digest kept the stock shape. This identifies the resource-creation path in this player. It does not identify the exact upstream caller or demonstrate another runner, an independently registered model, new collision or a second rendered view.

## Review without a game

The [standalone library](lib.rs) accepts owned inputs by shared slice. The entry point is [Fitter::transform](panel.rs). It can be called from a mod that already receives complete vertex and index blocks. It has no graphics device, game addresses or executable modification code. A local profile includes the SHA-256 cache key, an independent BLAKE3 pin and the geometry fit rules.

```rust
use tern_panel::{Fitter, MeshPair};
fn on_pair(fit: &Fitter, points: &[u8], triangles: &[u8]) -> Option<MeshPair> {
    fit.transform(points, triangles)
}
```

On a miss, leave both sources untouched. On success, use the returned vertex block and keep the original triangle block if `indices` is absent. Never reuse a fit across different assets or sessions. A host that receives individual buffers must pair them before committing either change.

```powershell
cargo test --locked --manifest-path examples/streamed_vehicle/panel/Cargo.toml
```

For the real input tests, run the [packer](../README.md) with Node 24 and use an isolated cache containing the Tern asset. Set `TEST_ROOT` to that profile's LOCALAPPDATA root, `TEST_SHA` to its lowercase SHA-256 and `TEST_KEY` to its lowercase BLAKE3. The tests use synthetic upload blocks and the original Tern. No donor data belongs in the checkout.

## Build the panel player

Use the [shared resource and server steps](../README.md). Start with a separate clean VODKA clone at `ad61e45734ef790fe2de3f16e425eb566e48fc2d` with the upstream build prerequisites. Set `$runner` to its path. Use only the adapter below in this clone. The patch contains changes to the GPL-licensed upstream source.

```powershell
$demo = (Resolve-Path examples/streamed_vehicle).Path
$panel = Join-Path $demo panel
if ((git -C $runner rev-parse HEAD) -ne "ad61e45734ef790fe2de3f16e425eb566e48fc2d") { throw "Wrong player revision" }
if (git -C $runner status --porcelain) { throw "Use a clean player" }
git -C $runner apply --check "$panel/vodka.patch"
if ($LASTEXITCODE) { throw "Panel adapter does not apply" }
git -C $runner apply "$panel/vodka.patch"
if ($LASTEXITCODE) { throw "Panel adapter failed" }
$gpu = Join-Path $runner crates/larp-gpu/src
Copy-Item -LiteralPath "$panel/panel.rs" -Destination $gpu
Copy-Item -LiteralPath "$panel/panel" -Destination $gpu -Recurse
cargo build --locked --release --manifest-path "$runner/Cargo.toml" -p larp --bin vodka
```

The adapter runs during initial GPU uploads. The code pairs successive complete blocks on a loader thread using a BLAKE3 digest and size for each. The [queue decision](panel/queue.rs) rejects changed allocations and intervening fills. If the renderer already took the first submission, a fresh vertex copy can precede the first index copy in the next batch. No submitted command list is edited. This requires the source adapter or an equivalent loader service. An ordinary SixM tick by itself cannot deliver those slices.

## Prepare a local match

Do this only in a disposable, private profile. The change can affect every instance sharing the same loaded mesh. Restart the player between runs. Only one verified vehicle file is used per process.

1. Start with a stock control, a vehicle run and a repeat in the panel player. Set `SIXM_PANEL_SURVEY=1` for these short diagnostics. It records local hashes and layout statistics during a bounded observation window beginning 42 seconds after the first upload. Keep logs private.
2. Compare adjacent vertex and index matches that occur once per vehicle run and are absent in the control. For a second diagnostic run, supply `SixM-panel-study.txt` in the profile root. One line per block, a lowercase BLAKE3 digest, a space and either `p1` for positions or `t1` for triangles. Increase the numeric suffix together for additional pairs. Check the reported counts, extents, face orientation and packed layout before choosing the hood. Do not reuse another build's measurements.
3. Write a local text profile outside the checkout. Line one holds the lift in metres, for example `0.045`. Each subsequent line is one reviewed pair with these space-separated fields, up to four pairs. Use a different alphanumeric name for each pair.

```text
name vertexBLAKE3 indexBLAKE3 vertexBytes indexBytes positionCount triangleCount referenceCount clusterCount
```

4. Disable the survey. Set the common environment in the [private run instructions](../README.md), then set these additional values **before launch**. The panel build has no extra vehicle draw. A fresh label guards against an old marker.

```powershell
$env:SIXM_VEHICLE_NATIVE = "1"
$env:LARP_RT = "off"
$env:LARP_RR = "0"
$session = [guid]::NewGuid().ToString("N")
$env:SIXM_TERN_BIND = "tern-$session.ready"
cargo build --locked --manifest-path "$panel/Cargo.toml"
```

5. Connect to the private server and wait for `vehicle stream: verified` in the current host log. Use the same LOCALAPPDATA profile in the second shell. With `$asset` set to the Tern generated by the packer, `$profile` set to the reviewed text file and `$session` copied from the launching shell, run the following before spawning the vehicle.

```powershell
cargo run --locked --manifest-path "$panel/Cargo.toml" -- $asset $profile $session
```

6. Wait for `Tern local panel trial ready` and then request the car. Require both loader events for each pair and the subsequent `Tern panel staged` receipt. Check the picture in addition to the logs. A loaded vehicle from an earlier spawn may already be resident. Close the test player to clear the change.

Keep local profiles, logs, caches, installed game files and captures out of contributions. The included source contains no donor blocks. Longer buffers and ray-tracing rebuilds are outside this adapter's contract.
