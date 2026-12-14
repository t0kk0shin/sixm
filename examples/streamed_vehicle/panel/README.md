# Tern hood on the Tulip

A private server sends the original Tern 06. The stock Tulip still owns the vehicle, material, hinges, collision and draw calls. An opt-in VODKA source adapter changes the hood during the initial upload. The separate preview renderer is absent from this build.

## What changed

* In the first experiment only the height and normals changed. That option remains available as a control.
* In the current experiment the fitter reads the streamed body triangles, scales and positions the cropped upper sheet, and retains source triangles inside the available clusters. It triangulates the blend to the existing perimeter. The buffers stay the same length and keep their original number of points, faces and references.
* The fitter decodes both finished blocks and looks for complete triangles from the placed Tern after quantization. The comparison is by all three packed positions, independent of the vertex numbers. Each distinct source triangle counts once. Seam faces and smaller subdivisions do not count as exact matches.

In a cold run the client fetched 381,799 bytes with zero cache reuse. The runner reported placed data on both inputs of all three matches. The parked Tulip opened its hood to a measured angle ratio of 0.995 and returned to zero with the preview pass and ray tracing off.

| Matched sheet | Selected triangles | Rewritten triangle words | Distinct Tern triangles recovered |
| --- | ---: | ---: | ---: |
| Fine | 1,428 | 1,160 | 267 |
| Middle | 626 | 585 | 136 |
| Coarse | 89 | 57 | 5 |

This is a fitted subset of the Tern sheet. The Tulip supplies the material, stripes and underside. The fitter projects four pairs of paint coordinates from the original sheet onto the new points. It smooths the transition while holding the retained source triangles and perimeter fixed. The black vent overlay from the full preview is separate. All three pairs were staged. The receipts alone cannot establish the distance at which the game draws each one. The work does not establish a new model key, new collision, a second rendered player, support on another runner or the exact title callback. Keep ray tracing off for this experiment.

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
3. Write a local text profile outside the checkout. Use `mesh 0.072` on the first line for the authored sheet. The number controls the vertical placement in metres (0.010 to 0.125). A number alone, such as `0.045`, selects the earlier height-only control. The names only label log entries. Each subsequent line is one reviewed pair with these space-separated fields, up to four pairs. Use a different alphanumeric name for each pair.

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

6. Wait for `Tern local panel trial ready` and then request the car. Require both loader events for each pair and the subsequent `Tern panel staged` receipt. For a mesh fit require `new_faces=true`, nonzero `recovered` and a clean in-game frame. A height-only control reports `new_faces=false`. Check the picture in addition to the logs. A loaded vehicle from an earlier spawn may already be resident. Close the test player to clear the change.

Keep local profiles, logs, caches, installed game files and captures out of contributions. The included source contains no donor blocks. Longer buffers and ray-tracing rebuilds are outside this adapter's contract.

## Filming a local hinge test

Only on the private loopback test build, set `SIXM_HOOD_CAMERA=1` alongside `SIXM_VEHICLE_NATIVE=1` before startup. Keep the car parked. Send each command below as one line in the existing local vehicle control file and wait for the result before the next.

* `park 0 0 -0.391 0 19 0 1 0` requests the resource's car while leaving the owner on foot. Wait for the local bind and a stationary car.
* Optionally enable the game's first-person view. `vantage 1.75 3.34` moves the local player to the ground by the front fender. The two numbers specify right and forward distances in metres from the car. Wait for ground confirmation, then turn toward the hood using the normal look controls.
* `bonnet 1` and `bonnet 0` request an open and a close through the game's normal vehicle controls. Check the measured angle and the visible hinge. The command applies only to the bound owner while parked with a confirmed driver or a nearby owner on foot and an empty driver seat.

No camera, raw mesh or screen capture is supplied by the public server. Restart the test player without the opt-in variables after the trial.

## Verify the second client

Build the [observer](../../../crates/larp-net/examples/vehicle_observer.rs) from this checkout. Start it after the owner has bound the parked car. Use your own loopback server's public certificate fingerprint for `$pin`. Run this from the repository root in a separate shell. The two caches must be different.

```powershell
$peer = Join-Path $env:TEMP ("tern-peer-" + [guid]::NewGuid())
cargo run --locked --release -p larp-net --example vehicle_observer -- 127.0.0.1:30129 $pin $peer 75 --hood
if ($LASTEXITCODE) { throw "Missing hood cycle" }
```

Wait for `observer binding` and `hood=closed` before the first command. Confirm that the logged digest is the resource's SHA-256. Send `bonnet 1` in the owner's control file. Wait for both a visible open hood and `hood=open`, then send `bonnet 0`. Require a final `hood=closed` on the same object, owner and ownership epoch. The observer checks the replicated door bit. Only the game on the owner machine measures the continuous hinge angle. The observer has no graphics device.

Reconnect with that cache and the expected SHA-256 in place of `--hood` to check reuse.

```powershell
cargo run --locked --release -p larp-net --example vehicle_observer -- 127.0.0.1:30129 $pin $peer 30 $hash
if ($LASTEXITCODE) { throw "Missing verified asset" }
```

Look for `received=0` and the full asset size under `reused`. This measures asset payload only. The handshake and replication still use the network. To check movement, omit the final argument and drive in the owner's game after the other client has bound the car. Compare `max_from_first` to horizontal displacement from the observer's first position, which can be smaller than total distance travelled.
