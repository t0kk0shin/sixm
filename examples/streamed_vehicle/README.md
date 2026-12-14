# Streamed vehicles in SixM

A Windows loopback experiment based on SixM `4665141`, the project's [stream-files work](https://github.com/traidy2222/sixm/commit/fb9eeff) and [VODKA ad61e45](https://github.com/skuza-oss/vodka/tree/ad61e45734ef790fe2de3f16e425eb566e48fc2d). The two players below are separate builds. Pick one per run.

| What to review | What draws the car | Starting point |
|---|---|---|
| Tern hood triangles on a Tulip | The game's own body draw with the stock paint, rig and collision | [Panel experiment](panel/README.md) and [portable Rust API](panel/panel.rs) |
| The complete Tern 06 coupe | An optional D3D12 pass using the live chassis and rendered view | [Renderer](renderer/vehicle.rs) and [chassis binding](../../mods/sixm/src/vehicle_lab/chassis.rs) |

The game owns the networked chassis, seats, drivetrain and suspension in both cases. The preview hides its stock body only after a successful draw. The panel experiment fits source triangles into the available hood clusters and keeps the stock draw. Its height-only control remains available. Neither build registers a new vehicle type or changes its collision. A working car body on an unmodified runner is still an open goal. Use the same research revision on the client and server.

## Follow one frame

1. [pack.mjs](pack.mjs) creates a required `stream/vehicles/preview.s6car` and a [server script](resource/server.luau). The script passes a resource-relative asset path to `spawn_car`. The server resolves it in that resource's published files and stores the digest on the reliable vehicle object. It survives driver changes and late joins without repeating on movement updates. No game assets or third-party vehicle binaries are included. The Tern coupe is generated here from original geometry.
2. [SixM streaming](../../crates/larp-net/src/streams.rs) sends bytes via the existing QUIC connection. The [cache](../../crates/larp-net/src/streams/cache.rs) verifies SHA-256 and reports transfer and reuse for this connection. A cache hit still requires verification. Server scripts never supply a local file path.
3. [The mod](../../mods/sixm/src/vehicle_lab.rs) waits for a joined loopback client, its verified asset and a server object with its digest. The preview also needs the optional player export. The client checks all three against its own session and follows the actual local instance of that server car.
4. On the [panel path](panel/README.md) the player's built-in draw takes over here. In preview mode [the loader](renderer/vehicle/mesh.rs) decodes bounded, data-only geometry and colours on a worker. [The GPU pass](renderer/vehicle/gpu.rs) builds one bottom-level acceleration structure per populated part and a top-level structure for the body and four wheel transforms. Movement changes the rays and wheel transforms. The full mesh stays resident.
5. [Pose selection](renderer/vehicle/motion.rs) matches recent game ticks to the actual rendered eye and forward vector. This keeps the body, wheel and camera samples together when the graphics queue is behind. Teleports clear history. [The shader](renderer/vehicle/car.hlsl) intersects the car in model space, compares against scene depth and writes linear HDR colour after DLSS. It approximates the paint, glass and contact shadows. Lighting and material response still need comparison against stock cars.

## Build a self-contained test resource

In a clean checkout of this research branch, run the following in PowerShell with Node 24 and the SixM Rust toolchain available. The packer refuses to overwrite an existing resource. Use a new private server directory.

```powershell
$demo = (Resolve-Path examples/streamed_vehicle).Path
$lab = Join-Path $env:TEMP ("sixm-car-" + [guid]::NewGuid())
$resources = Join-Path $lab resources
node --test "$demo/authoring/model.test.mjs"
node "$demo/pack.mjs" $resources tern
$asset = Join-Path $resources "vehicle-lab/stream/vehicles/preview.s6car"
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $asset).Hash.ToLowerInvariant()
cargo test --locked -p larp-net --lib streams::
cargo build --locked --release -p sixm-server -p sixm -p sixm-host
cargo build --locked --release -p larp-net --example vehicle_observer
```

For your own licensed GLB, pass `gltf path/to/car.glb` in place of `tern`. Read [the importer](authoring/import-glb.mjs) for the supported vertex streams, axes, material and wheel conventions. The optional `zForwardSwapLR` and `xForward` conventions adapt other source axes. The former also swaps left and right wheel labels. No model is fetched by this code. This importer does not parse YFT or YTD.

## Build the full-body preview player

Use a separate, clean VODKA clone at `ad61e45734ef790fe2de3f16e425eb566e48fc2d`. Follow [its build and runtime instructions](https://github.com/skuza-oss/vodka/blob/ad61e45734ef790fe2de3f16e425eb566e48fc2d/README.md) including DXC, D3D12 Agility, Streamline and DLSS. Set `$runner` to that clone's absolute path. The adapter patch contains changes to seven GPL-licensed files from that revision. The added rendering source lives beside the patch. Use the [repository license](../../LICENSE) for distribution.

```powershell
if ((git -C $runner rev-parse HEAD) -ne "ad61e45734ef790fe2de3f16e425eb566e48fc2d") { throw "Wrong player revision" }
if (git -C $runner status --porcelain) { throw "Use a clean clone" }
git -C $runner apply --check "$demo/renderer/vodka.patch"
if ($LASTEXITCODE) { throw "Adapter does not apply" }
git -C $runner apply "$demo/renderer/vodka.patch"
if ($LASTEXITCODE) { throw "Adapter failed" }
$gpu = Join-Path $runner crates/larp-gpu/src
Copy-Item -LiteralPath "$demo/renderer/vehicle.rs" -Destination $gpu
Copy-Item -LiteralPath "$demo/renderer/vehicle" -Destination $gpu -Recurse
cargo build --locked --release --manifest-path "$runner/Cargo.toml" -p larp --bin vodka
```

## Run privately

Save the following as `server.toml` in the new `$lab` directory. Run the newly built `sixm-server.exe --config server.toml --bind 127.0.0.1:30129 --no-open-port` from that directory. The example allows one request per connected player. A driver can start it and an observer can join later.

```toml
bind = "127.0.0.1:30129"
who = "home"
open_port = false
introduce = false
max_players = 3
first_join = false
resources = "resources"
time = "14:35"
minute_ms = 0
weather = "clear"
stream_player_kib = 8192
stream_server_kib = 16384
[list]
enabled = false
name = "Local vehicle lab"
```

Install this build of `sixm_host.dll` and `sixm.dll` in a dedicated test profile. Set `$modData` to its active SixM data directory (the folder containing `last-server.txt`). Leave the client cache empty to test a cold join. For the full-body preview, start the review player with hardware ray tracing, DLSS and Ray Reconstruction enabled. For the panel player, follow the [panel instructions](panel/README.md) with ray tracing disabled. Use the normal SixM menu to join `127.0.0.1:30129` in free roam with the fingerprint printed by your local server. Park the player on a clear road facing the lane before enabling the test.

```powershell
$env:SIXM_VEHICLE_LAB = "1"
$env:SIXM_VEHICLE_HASH = $hash
$env:SIXM_VEHICLE_CACHE = Join-Path $modData "stream-cache"
$env:SIXM_VEHICLE_CONTROL = Join-Path $lab "control.txt"
Set-Content -LiteralPath $env:SIXM_VEHICLE_CONTROL -Encoding ascii -Value "off"
```

Use another shell with the path to that same control file while playing. Set its single line to `drive 0 0 -0.391 0 19 0 1 0` to request the car and a seat. `park` leaves the player outside. `watch` follows a matching server car without seating the observer. Use `off` to restore the stock body in preview mode. A loaded panel stays changed until the test process exits. Restart the player when changing assets. The value `-0.391` is the host chassis origin offset in metres. `19` is a midday exposure setting. `1` enables the pass and `513` adds two further ray samples. Do not expose this local control file to a resource or a remote host.

For a second independent **headless** client, run `vehicle_observer.exe 127.0.0.1:30129 <public-server-fingerprint> <separate-cache-directory> 45` after the driver is seated. It checks the announced object against a different client's world state, logs the verified digest, counts distinct updates and reports travel from the first sighting. This tests replication and late joins separately from second-screen rendering.

## Reproduce motion checks

Set `SIXM_VEHICLE_TRACE=1` only while collecting measurements. These local diagnostics include world coordinates. Inspect `vehicle sample` and `vehicle motion` for the presented frame, the latest body pose, the selected pose and the actual view. Compare projections using the same eye, axes and view scale for both candidates. A chase camera can move relative to its car. Include side views, acceleration, hard braking, a fixed shot, wide cuts and a complete stop. Verify against the captured imagery too. A timing trace by itself cannot demonstrate occlusion, material quality or visibility continuity.

Check for `vehicle stream: verified` before the first bind, `confirmed driver` after entry and `restored stock body` after disabling. For a fresh cache the received byte count should match the resource size. Reconnect using the same cache and require zero transferred **asset** bytes. As a negative control use a different digest and confirm the custom body never appears. Keep captures and local logs out of commits.
