# One streamed car in SixM

This is a Windows, loopback-only experiment for reviewing how a server resource gets drawn in the game. It combines SixM `4665141` with the project's [stream-files branch](https://github.com/traidy2222/sixm/commit/fb9eeff) and an optional D3D12 pass for [VODKA](https://github.com/skuza-oss/vodka/tree/ad61e45734ef790fe2de3f16e425eb566e48fc2d). Start with [vehicle.rs](renderer/vehicle.rs) for the draw call or [chassis.rs](../../mods/sixm/src/vehicle_lab/chassis.rs) for entity binding.

**What the game owns** is the original, networked chassis. The game runs the seats, drivetrain, suspension and collision. The mod hides its body after a successful draw. The replacement geometry exists only in the renderer. It still has the stock collision envelope. There is no custom catalogue entry, new vehicle physics definition, interior, working door rig or claim of support on an unmodified player. A catalogue query accepted the known donor and rejected the unregistered test key. Loading a new archetype remains open.

## Follow one frame

1. [pack.mjs](pack.mjs) creates a required `stream/vehicles/preview.s6car` and puts the content digest in a [server script](resource/server.luau). No game assets or third-party vehicle binaries are included. The Tern coupe is generated here from original geometry.
2. [SixM streaming](../../crates/larp-net/src/streams.rs) sends bytes via the existing QUIC connection. The [cache](../../crates/larp-net/src/streams/cache.rs) verifies SHA-256 and reports transfer and reuse for this connection. A cache hit still requires verification. Server scripts never supply a local file path.
3. [The mod](../../mods/sixm/src/vehicle_lab.rs) waits for a joined loopback client, its verified asset and the optional player export. The server announces an object ID, owner and digest. The client checks all three against its own session and follows the actual local instance of that server car.
4. [The loader](renderer/vehicle/mesh.rs) decodes bounded, data-only geometry and colours on a worker. [The GPU pass](renderer/vehicle/gpu.rs) builds one bottom-level acceleration structure per populated part and a top-level structure for the body and four wheel transforms. Movement changes the rays and wheel transforms. The full mesh stays resident.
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

For your own licensed GLB, pass `gltf path/to/car.glb` in place of `tern`. Read [the importer](authoring/import-glb.mjs) for the supported vertex streams, axes, material and wheel conventions. `gt3rs` and `spectral` are source-specific conversion profiles. No model is fetched by this code. This importer does not parse YFT or YTD.

## Build the review player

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

Save the following as `server.toml` in the new `$lab` directory. Run the newly built `sixm-server.exe --config server.toml --bind 127.0.0.1:30129 --no-open-port` from that directory. The example uses one server-created car. One driver starts it and observers can join later.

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

Install this build of `sixm_host.dll` and `sixm.dll` in a dedicated test profile. Set `$modData` to its active SixM data directory (the folder containing `last-server.txt`). Leave the client cache empty to test a cold join. Start the review player in this shell with hardware ray tracing, DLSS and Ray Reconstruction enabled. Use the normal SixM menu to join `127.0.0.1:30129` in free roam with the fingerprint printed by your local server. Park the player on a clear road facing the lane before enabling the test.

```powershell
$env:SIXM_VEHICLE_LAB = "1"
$env:SIXM_VEHICLE_HASH = $hash
$env:SIXM_VEHICLE_FILE = Join-Path $modData "stream-cache/$hash"
$env:SIXM_VEHICLE_CONTROL = Join-Path $lab "control.txt"
Set-Content -LiteralPath $env:SIXM_VEHICLE_CONTROL -Encoding ascii -Value "off"
```

Use another shell with the path to that same control file while playing. Set its single line to `drive 0 0 -0.391 0 19 0 1 0` to request the car and a seat. `park` leaves the player outside. `watch` follows the announced server car without seating the observer. Replace the line with `off` to restore the stock body. Restart the player when changing assets. The value `-0.391` is the host chassis origin offset in metres. `19` is a midday exposure setting. `1` enables the pass and `513` adds two further ray samples. Do not expose this local control file to a resource or a remote host.

For a second independent **headless** client, run `vehicle_observer.exe 127.0.0.1:30129 <public-server-fingerprint> <separate-cache-directory> 45` after the driver is seated. It checks the announced object against a different client's world state, logs the verified digest, counts distinct updates and reports travel from the first sighting. This tests replication and late joins separately from second-screen rendering.

## Reproduce motion checks

Set `SIXM_VEHICLE_TRACE=1` only while collecting measurements. These local diagnostics include world coordinates. Inspect `vehicle sample` and `vehicle motion` for the presented frame, the latest body pose, the selected pose and the actual view. Compare projections using the same eye, axes and view scale for both candidates. A chase camera can move relative to its car. Include side views, acceleration, hard braking, a fixed shot, wide cuts and a complete stop. Verify against the captured imagery too. A timing trace by itself cannot demonstrate occlusion, material quality or visibility continuity.

Check for `vehicle stream: verified` before the first bind, `confirmed driver` after entry and `restored stock body` after disabling. For a fresh cache the received byte count should match the resource size. Reconnect using the same cache and require zero transferred **asset** bytes. As a negative control use a different digest and confirm the custom body never appears. Keep captures and local logs out of commits.
