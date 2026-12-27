# BeamCraft

A native MVR visualizer with local controls and optional network DMX input. Run the demo or open a local rig from the
StageCraft workspace.

```sh
cargo run -p beamcraft
cargo run -p beamcraft -- --optics
cargo run -p beamcraft -- /path/to/rig.mvr
```

The demo uses six Spectrum moving heads and two split-mode pixel bars.
Select 103 and change Gobo1 to see a different pattern on the deck. Select
107 to control eight RGB cells on the second break with one master dimmer
on the first. **Defaults** restores the selected device's GDTF defaults.
The demo look is set separately at startup.

The **Optics** demo starts in Studio. Fixture 102 moves the wheel through
adjacent slots. Fixtures 103 and 104 project rotating motifs through three
and six facets. Fixture 105 rotates a single gobo. The outer washes show
frost and warm or cool whites. Focus1 sharpens the gobos at a chosen throw.
The Optics mode uses 25 slots per head.
On 103, try Gobo1 at 190 for the petals or 240–255 for wheel travel,
Prism1 at 0, 64 or 128, and Frost1 from 0 to 255. Both rotation channels
stop at 128. Haze speed only controls the air.

Open a project or another rig with **Open…**, Cmd/Ctrl+O or drag and drop. Search by
fixture name, ID, layer or patch. Click a fixture in the list or near its
mounting point, then use **Frame selected**. Drag to orbit, right-drag to
pan and use the mouse wheel to zoom. On a trackpad, move two fingers to pan the surface under the pointer.
Pinch to move the camera toward that surface at a fixed field of view.
**Full screen** (F11) hides the panels and labels. Escape restores the workspace. **Fit rig** restores the scene overview. **Stage view**
frames the fixtures from audience height. Use **Fixture IDs** to reveal all
labels, including unresolved fixtures. The selected unit stays marked.

## Fixture controls

Select a row by fixture ID, name or address. Cmd/Ctrl-click toggles rows and
Shift-click selects a range; the same clicks work on the fixtures in the
viewport, anywhere on their body, with ranges in list order. Matching fixtures share the single-fixture controls,
including gobo thumbnails from the profile. Changing DMX mode resets only the
devices switching modes to their profile defaults. Mixed types share compatible
dimmer and colour controls. The **Fixture** tab offers a dimmer,
a colour picker for RGB emitters or CMY filters, swatches for every colour wheel, and the position and optics controls
available in the current mode. On RGB fixtures without a separate dimmer the
fader scales the emitters together. Picking a colour replaces the current
emitter mix, including white and amber. For a profile that declares Full CCT
and Full RGB endpoints, the picker selects RGB and the CCT control selects
temperature. **All DMX channels** exposes the original slots. Live input
remains read-only. Switch to **Scene** for exposure, atmosphere and materials.

## Show preparation

**Project → Save project…** (Cmd/Ctrl+S) writes a portable `.beamcraft`
archive. Reopen it with **Open…**, drag and drop, or pass its path at launch.
It includes the scene, embedded and locally attached fixtures, the current
levels and modes, material overrides, render settings, looks, cameras with
thumbnails, stage objects, media and fog mappings. A live input is captured
as a static snapshot. Opening a project never starts a receiver. Network
setup stays local to the machine. Keep private show files out of source control.

- **Looks** stores the complete fixture state, including all DMX breaks.
  Name a look, click **Store look**, then click its name to recall it. Set
  **Fade** to zero for a cut or up to 120 seconds for a timed transition.
  Multi-byte channels fade at their original resolution. Recall rejects
  incompatible profiles, missing fixtures or modes before applying any
  changes. Stop DMX reception before recalling a stored look.
- **Views** stores a camera and a 240 × 135 preview of the current stage.
  Choose a thumbnail or name to move to that view. **Travel** sets the
  duration. The orbit follows the shortest yaw arc with smooth acceleration
  and deceleration. Dragging or zooming interrupts the move.
- **Stage** adds standing figures, LED walls and projectors. Positions and
  sizes are in millimetres. Position anchors a person's feet, a wall's
  bottom centre or a projector lens. A wall faces negative Y at zero yaw.
  For a projector, set the target and the image dimensions at that target.
  The rotation control rolls the image. Projectors share the shadow budget.
- **Fog & airflow** detects numbered Fog, Haze and Fan attributes and
  accepts manual channel selection for up to eight sources. Wind uses
  world coordinates in m/s. Output history travels along the nozzle and
  wind vector, expands, then dissipates. The effect estimates plumes and
  does not simulate collisions with scenery or a physical fluid. Focus
  skips volumetric effects.
- **Takes** records the DMX input. Start the input, click **Record** in the
  toolbar and stop at the end. A take keeps every changed slot with the time
  its packet arrived, independent of the preview's frame rate, and the camera
  moves you make meanwhile. **Play** shows it again in place of the network
  until you stop it. Orbiting takes the camera over. **Export MP4…** renders
  it with the recorded moves, the current view or stored views, in full or in
  part. Takes are saved with the project. A recording ends by itself after an
  hour, at 192 MB of changes or when the input stops.
- **Project → Export PNG…** renders a still without UI or selection labels.
  **Project → Export MP4…** exports a silent H.264 movie using FFmpeg with
  libx264. Both offer HD through 3840 × 2160. Video needs even dimensions.
  Keep BeamCraft open until the progress indicator finishes. Cancellation
  discards the temporary file and preserves any previous output.

### Offline rendering

Choose **Preview** for one pass with the current settings. **Offline** uses
four full-resolution Studio passes with 36 samples along each haze ray.
**Maximum** uses 16 passes, 64 haze samples per ray, individual LED projections
and 1024 × 1024 shadow maps even when preview shadows are off. Both offline
levels process extra shadow casters in batches. The scene clock stays fixed
while rendering each frame. PNG defaults to Offline and the MP4 window to Preview.
`render_video` defaults to Maximum.

For video, choose what plays: **Looks and views** or a recorded take. Pick the
size (HD to 4K), 24 to 60 fps and the quality. BeamCraft renders a few frames
of the clip and shows the expected render time. During the export it shows the
time left. Clips last up to an hour.

Select stored looks and views in playback order. Each track distributes its
entries evenly across the clip. **Loop tracks** adds a transition back to the
first entry without duplicating the first frame. Haze, rotating optics and
media advance on the frame clock and may have different loop periods. Empty
tracks keep the current levels or camera. Live DMX levels are captured at
export start. Later console input and edits do not affect the movie.

One video job runs per session. The renderer reuses its GPU resources and
streams frames to FFmpeg. Rendering can use substantial GPU time. For a live
show, export afterwards. PNG export and view thumbnails are synchronous.

Images may be local PNGs or JPEGs. Importing movies requires FFmpeg with
the fd input protocol. A video loops silently at 12 fps for at most 12 s.
The project stores decoded 512 × 512 RGBA frames, so playback needs neither
FFmpeg nor the original file. Width and height control the display aspect.
Limits are 80 stage additions, 12 media items, four projectors, 512 MiB of
decoded frames, a 512 MiB embedded MVR and 1 GiB total unpacked entries.

## StageCraft link

**File → Open in BeamCraft…** starts a dedicated BeamCraft window for the
current StageCraft plan. The cube beside the view selector is highlighted
while connected. Repeating the action reuses that window. **Sync to BeamCraft**
immediately requests another snapshot. **Stop BeamCraft link** leaves the
last accepted scene open. Switching documents, opening an MVR directly in
BeamCraft or quitting StageCraft also ends the link.

- The first handoff from an active 3D or split view carries the target, orbit,
  distance and vertical field of view. BeamCraft uses perspective even for an
  orthographic source. From plan or sheets it fits the rig. Camera navigation
  stays independent after opening. Section cuts and plan annotations stay in
  StageCraft.
- Hidden layers and tags affect rendering. Hidden fixtures keep their patch
  entries. Visibility changes, edits, undo and redo trigger updates. A short
  delay groups rapid edits. Each update exports and reads a complete MVR
  in memory, so very large scenes can take longer. Failed updates leave the
  previous rig in place. The link uses private process pipes and writes no
  intermediate project files.
- Fixture UUIDs keep selection and local controls attached to the same units.
  During a [FixtureCraft comparison](../fixturecraft/README.md#stagecraft-link),
  the window shows **Draft** for the temporary rig. A revised profile with
  the same nonempty fixture type ID and mode keeps raw levels in overlapping
  slots of each break. New slots and incompatible profiles use GDTF defaults.
  BeamCraft retains atmosphere, render mode and live input. The original patch comes from
  StageCraft on each update. A running input keeps its chosen routes and
  warns about new, unmapped universes. Review them under **DMX input**.
  Opening a plan never starts network reception automatically.

For development, keep both executables in the same directory or set
`STAGECRAFT_BEAMCRAFT` to an absolute executable path before starting StageCraft.
The StageCraft GUI exposes `ui.beamcraft_open`, `ui.beamcraft_sync`,
`ui.beamcraft_status` and `ui.beamcraft_stop` through its CLI and MCP channel.
All take empty arguments. The status includes the linked process ID, requested
revision, pending and busy flags, last acknowledged scene counts and any error.
`last_applied.profiles` counts resolved fixtures by SHA-256 of their embedded GDTF.
The scene pipe uses stdin and stdout exclusively. For direct BeamCraft MCP
control use a standalone session as described below.

## What survives import

The viewer reads world transforms, UUIDs, fixture IDs, embedded profiles,
modes, patch addresses on every break and embedded GLB, self-contained glTF
and 3DS geometry, including symbols. Model instances share geometry and
each light keeps its own channel values. A missing profile keeps its patch entry and appears in red in the fixture list. Select it and choose **Load missing GDTF** to supply a local
file. Where the requested mode is missing, a warning identifies the fallback.
Changing a mode resets its faders and preserves the original patch addresses.
All edits are local to the preview. The input archive is never rewritten.

## DMX input

For a same-machine comparison, select the loopback interface and launch
BeamCraft with `BEAMCRAFT_LOOPBACK_ARTNET_PORT=16454`. Send the same ArtDmx
packets by unicast to 127.0.0.1 on that port and to the second receiver on
6454. This avoids competition for unicast traffic. The override accepts
ports 1024–65535 except 5568, applies only to loopback Art-Net and leaves
sACN and physical adapters unchanged. The monitor and `dmx_status` show the
effective port. Without an override, Art-Net continues to use UDP 6454.

BeamCraft starts in local mode. Loading a new rig stops the previous receiver.
The **Live** rendering preset only changes image quality. Use **DMX input**
to follow a desk in any rendering mode.

1. Open a rig and choose **DMX input**. Select the local lighting adapter by
   IPv4 address. Automatic uses a wildcard listener and the OS multicast route.
2. **Map from patch** creates a row for each patched universe across all breaks.
   Choose Art-Net or sACN as a starting point. Edit each row independently.
   **Wire** is the address the console transmits. **Rig** is the universe in
   the MVR. Only one route can drive each rig universe.
3. For sACN, choose whether to ignore preview frames (default), include them
   or listen only to preview frames. Click a row's status to inspect that route.
   Optionally enter a sender IP to accept only that source address.
4. Choose **Start input**. Close the window to see the whole stage. The DMX
   button shows how many routes are receiving. Reopen the window to inspect
   sources, frame age, rate and levels. Hover a slot to read its number and value.
5. **Stop input** restores your local faders. **Save setup** and **Load setup**
   keep routes and adapter settings on this computer, keyed by the rig's file
   path. Loading a saved setup never starts network input automatically.

| Protocol | Receiver | Initial mapping |
| --- | --- | --- |
| [Art-Net ArtDmx](https://art-net.org.uk/downloads/art-net.pdf) | IPv4 UDP 6454, directed unicast or existing broadcast | Port-Address 0 → rig 1, 1 → rig 2 |
| [sACN E1.31](https://tsp.esta.org/tsp/documents/docs/ANSI_E1-31-2018.pdf) | IPv4 UDP 5568, unicast or multicast for each configured wire universe | Universe 1 → rig 1, 2 → rig 2 |

For Art-Net, use explicit unicast to the BeamCraft computer. The receiver
does not advertise via ArtPollReply. The raw Port-Address is
`Net × 256 + Sub-Net × 16 + Universe` (0–32767). Hover the wire number for
the split address or the sACN multicast group. sACN wire IDs are 1–63999.
On macOS and Linux, an explicit interface scopes the receiving sockets.
On other platforms the adapter selects multicast membership, while unicast
can arrive on any adapter. Use a sender IP to filter a route.

The highest sACN universe priority wins. At equal priority or with multiple
Art-Net senders, the current source stays selected while active. BeamCraft
does not merge channels across desks. It tracks up to 32 sources per route.
Until the first frame, local values remain visible. A complete packet of
zero values is valid DMX. Missing slots in a short packet are zero. On
source loss (2.5 seconds for sACN, 5 seconds for Art-Net) or sACN termination,
a remaining source takes over. Otherwise the monitor flags the last levels as
held. A fixture with any routed break has read-only controls until stopped.
Unmapped breaks retain their local levels. Keep a break within its universe.

This is a receive-only preview. It sends no lighting levels, changes no
console settings and requires no Desk Manager. It processes frames as they
arrive. ArtSync, synchronized sACN playback and per-address priority are
outside this version.

## Rendering

**Live** is the default. **Studio** integrates scattering along the viewing
ray and samples the gobo inside the beam. **Focus** shows sharp beam boundaries
and a 500 mm grid across the deck. It keeps flux, throw distance, incidence
and diffuse spill while skipping haze, reflections and bloom. Toggle **Shadows** beside the exposure control in Focus.
All three project light onto visible geometry using camera depth.
The atmosphere controls are shared with [FixtureCraft](../fixturecraft/README.md).
**Exposure** adjusts emitted light by −4 to +4 stops in all three modes.
It leaves DMX, the rig and the ambient mesh illumination unchanged.
The lower right corner shows the frame rate while haze, optical effects or input are running.

**Room light** controls the ambient illumination of the room and housings
independently of console data and beam exposure. Studio with shadows enabled
adds screen-space contact shading around nearby surfaces. When working
in another app, a visible BeamCraft window continues to animate. Minimize
it to suspend drawing or set haze speed to zero to stop atmospheric motion.

**Fill light** scales a single diffuse bounce in Live and Studio. BeamCraft
traces the centre of each beam to static scenery or the ground. It estimates
reflected colour from the first surface, average texture colour, metal content,
iris opening and mask transmission. Nearby hits merge into soft sources,
limited to six in Live and twelve in Studio. The secondary path ignores
occlusion and the estimate can miss a partially lit object. **Bloom** adds
soft halos and **Lens flare** adds diffraction streaks to visible highlights.
Both work with haze at zero. Focus skips these three effects.

### Edit scenery in the preview

Shift-click a model (not a fixture) in the viewport or open **Materials** and choose a model.
Adjust its base colour, texture visibility, roughness and metallic fraction.
**Velvet**, **Oak**, **Steel** and **Black deck** are starting points. **Restore
original** brings back the imported per-surface values. An edit applies to
all placements of that model group, including every material on the mesh.
The panel shows the first surface's values until an override is set. The
session keeps edits across linked updates with matching model keys. Save a
BeamCraft project to keep edits after closing. The MVR stays unchanged.

The scenery pass reads per-primitive glTF base colours, UVs and external
PNG/JPEG base-colour maps from within the MVR. It never follows links
outside the archive. Up to 64 maps are sampled at 512 × 512 with mipmaps.
Object, class and layer names provide fallback finishes for curtains, walls,
wood, stage decks and metal structures. The lighting pass uses surface
colour and roughness for projected light. Image alpha is cut out below 50%.
Full glass transmission and embedded buffer-view textures are unsupported.
A layer named Grid is excluded from floor height estimation when there is
other scenery. Its geometry remains in the scene.

In Live and Studio, open **Surface lighting** for these controls.

- **Shadows** uses a 512 × 512 depth map from each selected light. Focus and Live
  prioritize up to eight of the strongest emitters and Studio up to 128.
  A Studio view at rest takes further lights in additional passes.
  A challenger must exceed a retained light's power by 25% to displace it.
  The main horizontal deck also has a permanent 2048 × 2048 footprint made
  from its triangles. This blocks direct light through the deck even when
  detailed shadows are off. Holes and edges remain open. Other elevations
  and vertical scenery still need shadow maps. The emitting fixture is excluded
  from its own map. Opaque meshes cast shadows, including objects outside
  the camera view. Studio also checks light visibility along each haze ray
  and filters receiver shadows. Motion outside a projection can reuse its
  cached depth map when its casters are unchanged.
- **Reflections** sets the strength of reflections on one horizontal plane.
  BeamCraft chooses the largest combined area of upward-facing triangles at
  the same height in the lower half of the rig, or the grid floor if none
  qualify. The mirrored camera renders at half resolution and uses the
  cheaper Live haze model. Set reflections to zero to skip that pass.
- **Roughness** spreads reflections and broadens specular highlights.
  Settings apply to the scene and do not alter imported files.

An explicit GDTF luminous flux normally takes precedence. For a multi-cell
fixture with a declared power between 0 and 15 W per cell, exactly 10,000 lm
is treated as a likely exporter default and flagged in the runtime warnings.
The GDTF remains unchanged. If flux is missing, the
preview estimates a budget for the active fixture at 40 lm per watt (up to
20,000 lm, or 6,000 lm without power data) and shares it across the emitters
with missing values. These estimates only affect rendering. Wide Wash and
Rectangle emitters (80° and above without a mask or iris restriction) show
their individual luminous surfaces, a soft local halo and light on receivers.
Nearby parallel cells on the same fixture share diffuse spill calculations.
Glow emits from the lens only. Live and Studio share the projection and
shadow map for compact groups of eight or more parallel cells with matching
colours and levels. Their individual lens surfaces remain visible.

Studio takes fewer steps through the haze while something moves: the camera,
the haze, a cue, live DMX or an effect. With more than 64 projections, the
haze of broad unmasked washes is then drawn at half the width and height with
depth-aware upsampling. Their light on surfaces, lenses, narrow spots, gobos,
iris cuts, geometry and the UI stay at native resolution. Drifting haze averages
its frames over four subpixel samples. Set haze speed to zero for the full
integration at rest. PNG and MP4 exports in offline or maximum quality always
use it.
The beam profile uses GDTF luminous flux, beam and field angles, distance,
zoom and surface incidence. Exposure is relative. These previews are not
calibrated lux measurements. The reflection pass has no wall mirrors or
recursive reflections. Fixture-level shadow flags and transparent materials
are not interpreted.

The runtime covers pan, tilt, dimmer, shutters, RGB/RGBW, HSB, CMY,
zoom, iris, strobe, independent cells, colour wheel slots
and two independent PNG gobo wheels. The light passes through both masks.
Indexed positions, signed rotation and whole-wheel travel are separate.
Colour temperature uses interpolated linear RGB estimates. A CTC channel
overrides the nominal lamp temperature. RGB fixtures retain their programmed
colours in the absence of a temperature channel. CTO and CTB shift the source
in mired from the uncorrected end of their range. Profiles that state only a
fraction get the shift of a full gel, unless a channel set names a temperature
such as `3200K`. Tint moves the light between magenta and green. The ends come
from the set names, otherwise the default level counts as uncorrected. Gel
colours are display estimates. UV is represented by violet. Strobe output can flash when a strobe channel is active.
A channel set with its own physical range takes precedence over the straight
line of its function.

Strobe functions show plain flashes, triangular pulses, opening and closing
ramps, sine and their random variants, for `Shutter1Strobe…` as well as
separate frequency, mode and duration channels. A flash lasts 25 ms, the GDTF
default, unless the profile has a duration channel. Pulses fill the cycle.
Each frame shows the mean over its duration, so a slow frame never misses a
flash. Random timing differs per fixture and shutter channel and repeats in an
export. Bursts have no group size in GDTF and are drawn as four flashes and a
rest. Duration and duty cycle written as sub-physical units are not read.

Wheel selection uses the channel sets and slot indices from the
[GDTF specification](https://github.com/mvrdevelopment/spec/blob/main/gdtf-spec.md).
The renderer uses 128 px monochrome masks and up to 256 distinct active masks.
Frost widens the projection and samples progressively blurred masks. Zoom
redistributes flux over the projected area. Closing the iris cuts the beam.

Prism1 uses up to 32 authored facet transforms, sharing flux between the
projections. Offsets are interpreted in beam radii. If every offset is zero,
the preview estimates a spread of 1.55 radii along the facet orientations.
A normalized rotation range ending at ±1 is treated as ±180°/s, with
direction and stop sets interpreted where available. These are estimates.
A wheel moves adjacent images across the aperture along a straight path.
`Focus1` always follows its DMX value. GDTF states neither unit nor direction,
so the channel is spread logarithmically from 2 m at its lower to 30 m at its
upper end, with the middle near 8 m. Gobos and beam edges blur in front of and
behind that distance, more for a large lens and a narrow beam. A
`Focus1Distance` channel and `Focus1Adjust` presets named `5 m` give the
distance directly. Fixtures without a focus channel stay sharp everywhere, and
so does the Focus rendering mode, which is meant for aiming.
Direct DMX channel mode masters can select between functions with overlapping
offsets. Function-level masters, virtual channel relations and optical
aberrations remain outside this preview.


## MCP

`rig_set_material` accepts partial updates. Supply an sRGB byte triplet for
`color`. Send `{"key":"<model key>","reset":true}` to clear the override.
`fixture_preview` accepts `glare` as a compatibility alias for `bloom`. If
both are present, their values must agree.

Launch `beamcraft mcp` to run a headless session or `beamcraft --mcp-window`
for a shared preview on stdio. Place an optional MVR or BeamCraft project path before the command.
The window closes when the client closes stdin.

`render_estimate` measures in the background. Read `estimate` from
`render_status`. During an export the status has `remaining_s`.

Keep the MCP connection open after `render_video`. Query `render_status`
for `state`, `frames`, `total`, `path` and `error` until the job is
`completed`, `failed` or `cancelled`. Closing the session cancels the job.
Output paths default to no overwrite. Use `quality` set to `preview`, `offline`
or `maximum`. This takes precedence over the legacy PNG flag `offline`.

| Tool | Example arguments |
| --- | --- |
| `dmx_status` | `{"universe":2}` |
| `dmx_start` | `{"interface":"127.0.0.1","preview":"ignore","routes":[{"protocol":"artnet","wire":0,"rig":1},{"protocol":"sacn","wire":101,"rig":2}]}` |
| `dmx_stop` | `{}` |
| `rig_open` | `{"path":"/path/to/rig.mvr"}` or `{"path":"/path/to/scene.beamcraft"}` |
| `show_info` | `{}` |
| `show_save` | `{"path":"/path/to/scene.beamcraft","overwrite":false}` |
| `look_store`, `look_delete` | `{"name":"Opening"}` |
| `look_recall` | `{"name":"Opening","seconds":1.5}` |
| `camera_set` | `{"target":[0,0,2000],"distance":12000,"yaw":-90,"pitch":5,"fov":35}` |
| `camera_store`, `camera_delete` | `{"name":"Front"}` |
| `camera_recall` | `{"name":"Front","seconds":2}` |
| `render_png` | `{"path":"/path/to/frame.png","width":3840,"height":2160,"quality":"maximum"}` |
| `render_video` | `{"path":"/path/to/show.mp4","width":1920,"height":1080,"quality":"maximum","duration":20,"fps":25,"looks":["Opening","Finale"],"cameras":["Front","Side"],"loop":true}` |
| `render_video` | `{"path":"/path/to/show.mp4","take":"Take 1","start":12,"duration":30,"fps":60,"quality":"preview"}` |
| `render_estimate` | `{"take":"Take 1","width":2560,"height":1440,"fps":60,"quality":"preview"}` |
| `render_status`, `render_cancel` | `{}` |
| `take_record` | `{"name":"Dress rehearsal"}` or `{}` |
| `take_play`, `take_delete` | `{"name":"Dress rehearsal"}` |
| `take_rename` | `{"name":"Take 1","to":"Dress rehearsal"}` |
| `take_stop` | `{}` |
| `stage_add` | `{"kind":"person","position":[0,0,450],"height":1750}` |
| `stage_add` | `{"kind":"wall","position":[0,2500,450],"path":"/path/to/clip.mp4"}` |
| `stage_add` | `{"kind":"projector","position":[0,-3000,4200],"target":[0,0,450],"path":"/path/to/slide.png"}` |
| `stage_update` | `{"index":0,"position":[1000,0,450],"yaw":30}` |
| `stage_remove` | `{"index":0}` |
| `fog_set` | `{"wind":[0.3,0,0],"sources":[{"uuid":"<fixture uuid>","kind":"haze","channel":0,"fan":1}]}` |
| `rig_inspect` | `{}` |
| `rig_frame_stage` | `{}` |
| `rig_materials` | `{}` |
| `rig_set_material` | `{"key":"<key from rig_materials>","color":[64,8,19],"roughness":0.97,"metallic":0,"texture":false}` |
| `rig_select` | `{"uuid":"00000000-0000-0000-0000-000000000067"}` |
| `fixture_attach` | `{"path":"/path/to/missing.gdtf","mode":"Standard"}` |
| `fixture_mode` | `{"mode":"Standard"}` |
| `fixture_inspect` | `{}` |
| `fixture_set` | `{"channel":15,"value":200}` |
| `fixture_defaults` | `{}` |
| `fixture_preview` | `{"mode":"studio","ambient":0.32,"fill":0.08,"bloom":0.55,"flare":0.04,"exposure_ev":-1,"haze":0.45,"speed":0.25,"shadows":true,"reflections":0.48,"roughness":0.42}` |

Use `dmx_status` with `{}` to list adapters and routes. The optional rig universe
adds its 512 levels, with slot 1 at index 0. Each route accepts an optional
`source` IPv4 address. The preview policy accepts `ignore`, `include` or `only`.
The example uses loopback for a sender on the same machine.

Use UUIDs from `rig_inspect` and zero-based logical channel indices from
`fixture_inspect`. The latter reports beam origins in mm and directions in
both local and world space. DMX values use each channel's native resolution.

Show commands use zero-based channel and stage indices. Reusing an existing
name replaces that snapshot. File commands require explicit `overwrite:true`
to replace an existing file. A timed recall starts immediately. Later calls
sample its elapsed time. Omit `seconds` for an immediate cut. Use **show_info**
to inspect the current camera and stage.

## Tests

```sh
cargo test -p fixture-runtime -p beamcraft
cargo test -p beamcraft render_rig -- --ignored
cargo test -p beamcraft occlusion_and_reflections -- --ignored
cargo test -p beamcraft local_rigs -- --ignored
cargo test -p beamcraft input::tests::loopback -- --ignored
cargo test -p beamcraft input_monitor -- --ignored
```

The loopback and monitor tests use ephemeral UDP ports to avoid competing with active receivers. The render tests need a wgpu adapter. Set `BEAMCRAFT_SCREENS` to an existing
directory to save the demo views. Local tests use ignored MVR archives under
`testdata/private` and do not write images of those rigs.


### Comparing local rigs

Set `BEAMCRAFT_RIG` to an absolute MVR path and `BEAMCRAFT_SCREENS`
to an existing output directory. Run
`cargo test --release --locked -p beamcraft review_rig -- --ignored --nocapture`.
The native offscreen test records the overview, alternate views and selected
fixture groups. The group shots filter names, so they may be empty in other
rigs. `BEAMCRAFT_LEVELS` optionally supplies local JSON levels keyed by FID
and zero-based channel index. The test times 30 frames after five warmups
including GPU completion. It excludes window presentation and PNG encoding.
