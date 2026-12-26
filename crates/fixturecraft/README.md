# FixtureCraft

Native GDTF viewer and editor. Run from the StageCraft checkout with a synthetic
moving head or pass a local GDTF file.

```sh
cargo run -p fixturecraft
cargo run -p fixturecraft -- --edit /path/to/fixture.gdtf
```

Open a file with the toolbar, Cmd/Ctrl+O or drag and drop. Select a mode and move
the sliders or type a DMX value. The numbers next to each attribute give the
one-based break and offsets. **Defaults** restores the mode's initial values.
Drag the scene to orbit, right-drag to pan and scroll to zoom. You can orbit
all the way under a fixture. The floor is hidden when seen from below.
**Lens view** looks into the first beam at its current angle. **Reset view**
returns to the whole fixture.

## StageCraft link

Right-click a fixture in StageCraft's plan or 3D view and choose **Edit in
FixtureCraft…**. The inspector and the fixture library offer the same action.
Opening a fixture selects its patched mode. Opening a library entry uses the
chosen library mode or the first available mode. Each plan links one profile
at a time. Both helpers run beside the StageCraft executable. Development
builds can set `STAGECRAFT_FIXTURECRAFT` and `STAGECRAFT_BEAMCRAFT` to absolute
executable paths.

1. Edit a field and click **Apply** to update the draft, or move geometry.
   StageCraft sends BeamCraft a temporary rig for every instance of that
   library key. Other entries keep their own profiles, even for identical
   source files. **Loaded in BeamCraft** confirms the viewer received the
   profile. An invalid draft restores the project version in the viewer.
2. Switch between **Show original** and **Show draft**. These changes leave
   the plan and its history untouched.
3. **Apply to project** replaces the embedded entry in one undo step and
   establishes the new original. Save in StageCraft to persist it. The
   original GDTF on disk is untouched. **Disconnect** restores the current
   project version in the linked viewer and keeps the editor copy available.

StageCraft checks every used mode, the order and identifiers of DMX breaks
and any new patch conflicts on footprint changes. Fix errors in the draft or
repatch first. Replacing the project entry elsewhere, including via StageCraft
undo, detaches the editor to protect its local work. Reopen to edit the new
version. Opening another plan ends both links.

### Linked commands

Use StageCraft's GUI command channel via CLI or MCP. The link uses private
pipes and accepts embedded archives up to 256 MiB.

- `ui.fixturecraft_open` takes `{"id":"<fixture UUID>"}`, `{"key":"<library key>"}`
  or `{}` for a single selected fixture. Wait for `ui.fixturecraft_status`
  to report `ready`.
- `ui.fixturecraft_tool` accepts arguments such as
  `{"name":"fixture_tree","arguments":{"tag":"Beam"}}`. Poll
  `ui.fixturecraft_status` until the returned `request` matches and `reply`
  contains `result` or `error`. Send one request at a time. Inspection, DMX,
  edits, local history and measurement tools are available. File operations
  stay outside the link.
- Send `project_compare` with `{"original":true}` or `{"original":false}`.
  For a validated draft wait for its `revision`, a non-null `draft` hash and
  `viewer` equal to `loaded` to confirm the preview. Send `project_apply` with
  the exact `revision` after review. Wait for `applied` to match it and
  `asset` to equal the draft hash. Check `error` for rejected changes.
- `ui.fixturecraft_stop` disconnects the editor.

## Editing

Choose **Edit fixture** or start with `--edit`. **New** starts a dimmer,
moving head or Spectrum with a fresh fixture type UUID. The original viewer
remains available by toggling **Edit fixture**. On macOS,
`scripts/macos-fixturecraft.sh` builds an ad-hoc signed local app in
`dist/editor/FixtureCraft.app`.

Try a shutter repair with the built-in Bench Spot.

1. Choose **DMX** and select **8/1 Open** under Standard → Shutter1.
2. Click **Before 7**. The shutter closes. The selected channel appears first
   below the 3D view. Test buttons use the channel's native resolution.
3. Move **DMX start** to `7/1` with the slider or type the value. Click
   **Apply**. The beam turns on at the same DMX input. **Revert** drops
   pending fields, **Undo** and **Redo** step through applied changes.
4. Toggle **Show original** and **Show draft** to check the difference.
   The comparison keeps the camera and copies matching break and slot values.
   It requires a mode with the same name in the original. The inspector
   and faders continue to control the draft.
5. Check the status at the top right for errors and preview warnings.
   Choose **Export…** or Cmd/Ctrl+S to write a GDTF. Choose a new filename
   to keep the input on disk. Export preserves the original comparison
   and history until another file is opened.

The tree also exposes fixture metadata, models, geometry, axes, beams, wheel
slots and their references. Local translation uses mm, rotation uses degrees
and model dimensions use metres. Add a mode under **DMX modes**, then select
its **Channels** container and add a channel. Pick a geometry and attribute
and enter one to four comma-separated, one-based slots in coarse-to-fine
order. A logical channel and initial function are created automatically.
New ranges must be in increasing order for ordinary functions.

Draft history is in memory. Applied edits patch the original UTF-8 XML and
recompile the preview. Export checks common links, slot collisions, ranges
and archive integrity. It reopens the generated ZIP and compares its contents
with the draft before writing. Unknown XML outside edited elements and
untouched resources are retained. The checks cover a subset of GDTF. Review
complex dependencies and vendor links separately, especially after renaming
or removing elements. Editing an asset reference does not import a new file.
Files with ambiguous archive entries or unsupported XML encodings cannot be
exported through the editor.

## Model a fixture from measurements

Choose **New → Measured moving head** for a hanging, single-lens fixture.
For a profile already on the bench, choose **Measurements**. Adjust values
in millimetres. You can also send measurements from a chat client connected
to the same FixtureCraft window via MCP. Keep photos and drawings in the
chat. The client reads dimensions and provides a short source for each value.
Values inferred from photos are estimates. Unknown dimensions retain the
current profile or template values.

The left panel shows approximate front and side outlines at zero rotation.
Crosshairs mark joint centres. The central 3D view follows the DMX faders.
Use **Show current** to compare at the same levels. Clear a checkbox to skip
a proposed value. Drag a value or click to type a correction. The original
submission remains visible during review. **Apply changes** commits the
selected geometry as one undo step. **Discard** leaves the profile unchanged.
Source notes are kept in the pending review only. Resolve the review before
exporting or switching modes.

The measured head has twelve linked dimensions. Width is X, depth is Y and
height is Z. Both `tilt_drop` and `overall_height` measure **down** from
the mounting face, respectively to the tilt centre and the front lens face.
`head_height` includes the lens. Arm thickness, bearings and barrel proportions
are approximated. Verify clearance, optical values and DMX mapping separately.
The GDTF contains standard primitives and the numeric template parameters.
Direct changes to the generated model or geometry block switch the
measurement editor to individual part dimensions to preserve those edits.

For existing profiles the available keys come from `fixture_model_inspect`.
`model:BaseModel:width` controls GDTF Length (X), `depth` controls Width (Y).
A shared model affects all its instances. An imported mesh may retain its own
scale. Geometry coordinates such as `geometry:Beam:z` are signed offsets from
the parent in the unposed frame. The beam diameter controls BeamRadius and is
independent of a separate lens model. Ambiguous names are omitted.

### Chat workflow

1. Open a file or call `fixture_new` with `{"template":"measured_head"}`.
2. Call `fixture_model_inspect`. Use the returned revision and exact keys.
   On large profiles, pass `{"filter":"Beam"}` to narrow the results.
3. Call `fixture_model_propose` with a measurement list like the example below.
   Use `drawing` for dimension labels, `measured` for physical measurements
   and `estimate` for inferred values. An optional `enabled: false` keeps a
   questionable value visible but unchecked.
4. Leave the proposal open for review. Each manual correction changes its ID.
   Use the latest ID from `fixture_model_inspect` for an explicit apply or
   discard via MCP. The tool rejects stale IDs.

```json
{
  "revision": 1,
  "measurements": [
    {"key":"base_width","mm":448,"basis":"drawing","source":"Front elevation, sheet 1"},
    {"key":"tilt_drop","mm":352,"basis":"measured","source":"Top face to tilt axle"},
    {"key":"lens_diameter","mm":176,"basis":"estimate","source":"Scaled from front photo"}
  ]
}
```

## Visual geometry editing

In **Edit fixture**, click a solid part to select it in the tree. The amber
highlight includes its children. Double-click or use **Frame part** to fit
the selection. Select **Geometry** in the tree to reach joints and parts
without a visible model. **Select joint** goes to the nearest parent axis.
If a channel drives the selected part, it appears first below the preview.

- **Move** uses arrows along the local X (red), Y (green) and Z (blue) axes.
  **Rotate** uses rings around those axes. The handles describe the authored
  frame before the selected part's own DMX rotation. They follow all moving
  parents. Drag away from the handles to orbit.
- Hold Shift or enable **Snap** for 5 mm or 5° steps. The mesh, lens and beam
  respond throughout the drag. Release for one undo step or press Escape to
  cancel. Numeric fields show the local transform relative to the parent.
  Use **Apply** or **Revert** for changes made in the fields.
- On an **Axis**, enable **Edit pivot** to move the rotation centre or rotate
  the joint frame. The neutral pose of its payload stays fixed. If a model
  was attached directly to the joint, it moves onto a new housing child
  with a compensating transform. The channel stays on the original joint.
  Sweep pan or tilt and toggle **Show original** to inspect the new motion.
- Editing a geometry reference changes that placement. Children of a shared
  template affect every instance. The inspector reports the instance count
  in this mode. Ambiguous picking targets and unsafe pivot changes, such as a
  referenced template root or an unknown child, are rejected.

## Rendering

Choose a mode in the toolbar. All three use the same local DMX state.

| Mode | Use |
| --- | --- |
| Focus | Inspect aim with a grid and sharp edges. Light still falls off with distance. Haze and bloom are disabled. |
| Live | Preview animated haze on the beam surface with lower rendering cost. |
| Studio (default) | Sample the haze along each viewing ray inside the beam, stopping at the floor or visible geometry. |

In Live and Studio, **Haze** controls density in the room and the shafts of
light. At zero, the aperture and floor spot stay lit. **Wisps** varies the
density from uniform to patchy. **Turbulence** controls the distortion of
the clouds. Set **Speed** to zero to freeze them. **Reset** in Atmosphere restores the four air controls.
**Bloom** produces soft halos around luminous areas. **Lens flare** controls
diffraction streaks separately. **Fill light** scales the diffuse bounce
from the floor. All three are disabled in Focus. The legacy MCP field
`glare` is an alias for `bloom`.
Settings last for this session and survive a fixture or DMX mode change.
**Surface lighting** controls the strength and roughness of the floor
reflection. Shadow maps are used when other objects are present in
[BeamCraft](../beamcraft/README.md#rendering). A lamp does not cast a shadow
on its own beam. The renderer estimates relative brightness from the beam
and field angles, zoom, luminous flux, throw distance and incidence.

The **Exposure** slider affects preview light by −4 to +4 EV. One stop
doubles or halves the rendered light without changing DMX. Missing luminous
flux is estimated per fixture and shared among its emitters. See the
[BeamCraft rendering notes](../beamcraft/README.md#rendering).

The preview simulates pan, tilt, dimmer, shutters, RGBW, HSB, CMY, zoom,
iris, strobe with pulses and random patterns, colour wheels, indexed and rotating PNG gobos,
wheel travel, prism facets, frost and multicell
fixtures. Amber, warm and cool white, colour temperature, CTO, CTB and tint use approximate
display colours. UV appears violet to show which pixels are active. Nested RGBW
controls gate the four components before mixing. Strobe channels can produce flashing output. Try the bundled
[Spectrum profile](../../testdata/gdtf/BeamCraft@Spectrum.gdtf).
It needs explicit physical ranges for motion and shutter. Inspect warnings for
incomplete profiles. Unmapped channels can still be inspected as raw values.
The **Optics** mode exposes both rotation channels, three- and six-facet
prisms, frost, CTC and focus. See the [optical approximations](../beamcraft/README.md#rendering).
**Room light** sets ambient illumination without changing the DMX levels.
The preview supports direct channel mode masters with disjoint ranges.
It omits virtual channels, function-level mode masters and photometric calibration. For live DMX, load the
profile into a rig in BeamCraft.

## MCP

Launch the built binary with `mcp` for a headless session or `--mcp-window` for
a window sharing the same session as the client. End of input requests
window closure. Unsaved edits trigger a confirmation. Each process owns its fixture and starts with Bench Spot.

| Tool | Arguments |
| --- | --- |
| `fixture_open` | `{"path":"/absolute/path/to/fixture.gdtf"}` |
| `fixture_new` | `{"template":"measured_head"}`, `moving_head`, `dimmer` or `spectrum` |
| `fixture_model_inspect` | `{}` or `{"filter":"Beam"}` |
| `fixture_model_propose` | See [Chat workflow](#chat-workflow) |
| `fixture_model_apply`, `fixture_model_discard` | `{"id":123}` using the current proposal ID |
| `fixture_defaults` | `{}` |
| `fixture_tree` | `{"tag":"ChannelFunction"}` or `{}` for all nodes |
| `fixture_transform` | `{"node":42,"revision":0,"axis":"z","move_mm":12,"pivot":true}` |
| `fixture_edit` | `{"node":42,"revision":0,"attributes":{"DMXFrom":"7/1"}}` |
| `fixture_validate` | `{}` |
| `fixture_undo`, `fixture_redo` | `{}` |
| `fixture_export` | `{"path":"/absolute/path/to/edited.gdtf"}` |
| `fixture_mode` | `{"mode":"Standard"}` |
| `fixture_inspect` | `{}` |
| `fixture_preview` | `{"mode":"studio","ambient":0.32,"haze":0.48,"wisps":0.62,"turbulence":0.5,"speed":0.32,"bloom":0.55,"flare":0.04,"fill":0.08,"shadows":true,"reflections":0.48,"roughness":0.42}` |
| `fixture_set` | `{"channel":3,"value":7}` |

For a transform, pass `axis` as `x`, `y` or `z` and exactly one of
`move_mm` and `rotate_deg`. Both values are relative to the authored local
frame. The optional `pivot` flag defaults to false and only applies to an
Axis. A pivot edit may add a housing node, changing later node IDs.

Use the matching node ID and revision from `fixture_tree` in place of
the example numbers. Refresh after each edit. The optional revision guard
rejects stale changes. The default action is `set`. For `add`, supply the
parent node, child `tag` and string-valued `attributes`. For a new
`DMXChannel` include `Attribute`, `Geometry` and `Offset`. Other actions are
`duplicate` and `remove`. Opening or creating a fixture with unsaved edits
requires `"discard":true`. Replacing an existing export requires
`"overwrite":true`.

Preview arguments are optional. Pass `focus`, `live` or `studio` for the
render mode, a boolean for `shadows`, −4 to +4 for `exposure_ev` and values from 0 to 1 for the remaining controls. Invalid changes
leave the whole preview unchanged.

Use the zero-based channel index returned by `fixture_inspect`. A 16-bit pan
uses one index and a value from 0 to 65535. On Bench Spot, change channel 3
from 7 to 8 to open the shutter. Results include positions in mm, direction
vectors, intensity and warnings.

## Verification

```sh
cargo test -p fixture-runtime -p fixturecraft
cargo test -p fixturecraft ui::tests -- --ignored
cargo run -p fixturecraft -- --benchmark
cargo run --release -p fixturecraft -- --benchmark-surfaces
```

The optional preview and editor tests use a native GPU. Set
`FIXTURECRAFT_EDITOR_SCREENSHOT` to a PNG path for the edited shutter view.
Use `FIXTURECRAFT_GEOMETRY_SCREENSHOT` for the selected tilt joint and
`FIXTURECRAFT_MEASURE_SCREENSHOT` for the measurement review. Set `FIXTURECRAFT_SCREENSHOT` to a
PNG path to keep the image and the test views beside it. The Live benchmark draws 32, 128 and 512 copies of the
same precomputed pose at 1920 × 1080 with 4× MSAA. It times the render call
through GPU completion for 60 frames after five warmups. It excludes window
presentation, input and DMX evaluation. The crossing case aims all fixtures at
a common point. These are isolated rendering timings for a simple scene.


The surface benchmark moves the crossing point past a horizontal blocker.
For each rig size it times the same sequence first with shadows and
reflections disabled and then with both enabled. The reported interval
includes shadow-map updates but excludes instance placement calculations.
