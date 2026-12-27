<p align="center">
  <img src="assets/app-icon/stagecraft-256.png" width="128" alt="StageCraft icon">
</p>

<h1 align="center">StageCraft</h1>

<p align="center">
  Stage and lighting planning: floor plans, stage machinery, truss, GDTF fixtures, patch,
  3D, and plotted sheets. Native, fast, and fully scriptable.
</p>

<p align="center">
  <a href="https://github.com/RuegerEvents/stagecraft/releases/latest">Download</a> ·
  <a href="docs/spec/overview.md">What it does</a> ·
  <a href="docs/roadmap.md">Roadmap</a>
</p>

<table align="center">
  <tr>
    <td align="center" width="33%"><img src="assets/app-icon/stagecraft-256.png" width="72" alt=""><br><b>StageCraft</b><br>Plan the stage and the rig,<br>patch it, print the plots</td>
    <td align="center" width="33%"><a href="#beamcraft"><img src="assets/app-icon/beamcraft-256.png" width="72" alt=""><br><b>BeamCraft</b></a><br>See the show: a live<br>visualizer for MVR rigs</td>
    <td align="center" width="33%"><a href="#fixturecraft"><img src="assets/app-icon/fixturecraft-256.png" width="72" alt=""><br><b>FixtureCraft</b></a><br>View, fix and build<br>GDTF fixture profiles</td>
  </tr>
</table>

Three native apps in one repository. Each runs on its own, and StageCraft hands its plan
to the other two [while you work](#working-together).

![The plan of a small proscenium theatre with battens, curtains, wings and a front-of-house truss](docs/screenshots/plan.png)

## StageCraft

StageCraft is a planning tool for theatre, events and touring in the spirit of
Vectorworks Spotlight, built in Rust. Draw the room, set the stage, hang the rig, patch
it and print the plots. Every action is a command, so the same things you do with the
mouse can be done from the command palette, the CLI, a script, or an AI over MCP.

### What it does

- **Rooms as a parametric sketch.** Walls and floors follow a constraint sketch with
  driving dimensions: change the portal width and the stage, the portal and everything on
  it follow. Type lengths while you draw, with heads-up boxes in mm, cm, m or feet and
  inches.
- **Stage objects.** Portals, main curtains (open, closed, gathered), wing sets with legs
  and borders, fly bars with trim heights, platforms with real systems (Bütec,
  Nivoflex), ceilings, seating rows and blocks.
- **The building around it.** Roof slopes with dormers, walls that follow them, stairs with
  landings, railings, and beams that fixtures hang on like on truss.
- **Rigging.** Truss in common profiles that joins into runs with corners, bases,
  hoists, and load sums per truss and per fly bar, fixture weights included.
- **Fixtures from GDTF.** Import files or search [GDTF Share](https://gdtf-share.com) from
  inside the app. Real 3D geometry, modes, multi-break patch with conflict checks,
  auto-patch, FID/CID numbering and plan symbols.
- **3D.** A GPU view with orbit, section planes with filled cuts, and the stage from any
  seat in the house.
- **Sheets.** Viewports of plan, elevations, sections, hidden-line views and rendered 3D
  on paper, with labels, legends, fixture lists, title blocks and dimensions. Exported as
  vector PDF or SVG, in English or German.
- **Exchange.** MVR import and export (tested against Vectorworks and grandMA3), glTF,
  OBJ, STL, FBX and 3DS models, plus PDF, SVG, DXF, DWG and image underlays that you can
  calibrate to scale.
- **Made to be driven.** A command palette (⌘K) with German and Vectorworks aliases,
  a local JSON-RPC control channel, a CLI and an MCP server: an AI can build a whole
  venue the same way you would.

| | |
|---|---|
| ![The stage seen from the auditorium in 3D](docs/screenshots/3d-stage.png) | ![A sheet with plan, fixture list, legend and title block](docs/screenshots/sheets.png) |
| The stage from the house | Sheets: viewports, labels, legend, title block |
| ![The command palette with groups of commands](docs/screenshots/palette.png) | ![Drawing a wall with a typed length and angle](docs/screenshots/typed-dimensions.png) |
| Command palette (⌘K) | Typed dimensions while drawing |

![A room drawn as a constraint sketch with dimensions](docs/screenshots/sketch.png)

## BeamCraft

![A show with 30 moving heads and pixel bars, rendered in BeamCraft](docs/screenshots/beamcraft-show.png)

BeamCraft opens a whole MVR rig and shows it lit. Use local faders or connect a console.

- **Real optics from GDTF.** Pan, tilt, zoom, iris, focus, frost, two gobo wheels, prisms,
  colour mixing, CTO, CTB and tint, strobes with pulses and random patterns, and every
  pixel on its own address.
- **Light in the air.** Haze that drifts, beams with gobos inside them, shadows,
  reflections, fog plumes and wind. **Live** and **Studio** trade speed for detail, and
  **Focus** shows clean beam edges for aiming.
- **Live input.** Art-Net and sACN with routing per universe, source priorities and a
  signal monitor.
- **Record and export.** Record the DMX input with your camera moves, play it back, and
  render it as PNG or MP4 up to 4K. The export measures how long it will take.
- **Rehearse without a desk.** Looks with fades, stored camera views, LED walls,
  projectors and standing figures, all saved in one project file.

![The BeamCraft window with a rig, fixture controls and the video export](docs/screenshots/beamcraft.png)

[BeamCraft manual](crates/beamcraft/README.md)

## FixtureCraft

![Moving the pivot of a moving head in FixtureCraft](docs/screenshots/fixturecraft.png)

FixtureCraft opens GDTF profiles, shows how they react to DMX and repairs them.

- **Try every channel** with the same optics and rendering as BeamCraft.
- **Edit in place.** Change DMX ranges and attributes, or move and rotate parts and pivots
  with handles in 3D. Undo, compare with the original at the same DMX values, and export
  a checked copy. Parts of the file it does not know stay untouched.
- **Build from measurements.** Create a moving head from photos and drawings with an AI in
  chat and review every dimension before it is applied.

[FixtureCraft manual](crates/fixturecraft/README.md)

## Working together

- **File → Open in BeamCraft…** in StageCraft shows the current plan as a lit rig. It
  follows your edits, unsaved changes and undo included.
  [Details](crates/beamcraft/README.md#stagecraft-link)
- **Edit in FixtureCraft…** on a fixture in plan or 3D opens its embedded profile.
  BeamCraft shows the draft on every fixture of that type. **Apply to project** updates
  the plan in one undo step. [Details](crates/fixturecraft/README.md#stagecraft-link)

## Install

Download the latest build from
[Releases](https://github.com/RuegerEvents/stagecraft/releases/latest):

- **macOS (Apple Silicon):** open the `.dmg` and drag StageCraft into Applications.
  The app is not notarized yet, so open it the first time with right-click → Open (or run
  `xattr -dr com.apple.quarantine /Applications/StageCraft.app`).
- **Windows and Linux:** unpack the archive and run `stagecraft`. These builds are new
  and less tested than macOS.

Release 0.2.0 contains StageCraft only. BeamCraft and FixtureCraft come with the next
release, until then build them from source. BeamCraft needs
[FFmpeg](https://ffmpeg.org) to export MP4 and import video.

## Build from source

You need a recent stable Rust toolchain (edition 2024).

```sh
cargo run -p stagecraft-app --release      # StageCraft
cargo run -p beamcraft --release           # BeamCraft with a demo rig, or pass an .mvr
cargo run -p fixturecraft --release        # FixtureCraft with a demo head, or pass a .gdtf
cargo test                                 # the test suite
scripts/macos-dmg.sh                       # dist/StageCraft-<version>-macos-arm64.dmg
scripts/macos-beamcraft.sh                 # dist/editor/BeamCraft.app (.beamcraft and .mvr)
scripts/macos-fixturecraft.sh              # dist/editor/FixtureCraft.app (.gdtf)
```

The links between the apps need all three binaries in one folder:
`cargo build --release -p stagecraft-app -p beamcraft -p fixturecraft`.

On Linux, install the windowing and GTK headers first (see
[`.github/workflows/ci.yml`](.github/workflows/ci.yml) for the list).

## Drive it from the outside

Every function is a command with a JSON schema. A running app announces itself on
`127.0.0.1` with a token; the same binary talks to it.

```sh
stagecraft commands                                  # list every command
stagecraft exec object.list                          # run one in the running app
stagecraft exec sheet.export_pdf '{"path":"plot.pdf"}' --file show.stagecraft
stagecraft serve show.stagecraft                     # headless, no window
```

To let an AI assistant work in StageCraft, add it as an MCP server:

```json
{ "mcpServers": { "stagecraft": { "command": "/Applications/StageCraft.app/Contents/MacOS/stagecraft", "args": ["mcp"] } } }
```

BeamCraft and FixtureCraft are MCP servers too: `beamcraft mcp` and `fixturecraft mcp` run
without a window, `--mcp-window` shares the visible session.

## How it is built

| Crate | What |
|---|---|
| `stagecraft-core` | document model, every command, undo/redo, `.stagecraft` files (builds for WASM) |
| `stagecraft-geom` | plan primitives and meshes for every kind of object, picking, snapping |
| `stagecraft-sketch` | the 2D constraint sketch (solver: [ezpz](https://crates.io/crates/ezpz)) |
| `stagecraft-gdtf` | GDTF reader and GDTF Share client |
| `stagecraft-mvr` | MVR reader and writer |
| `stagecraft-hlr` | hidden-line removal for vector views |
| `stagecraft-sheet` | sheet composition, labels, PDF and SVG |
| `stagecraft-underlay` | PDF, SVG, DXF, DWG and image underlays |
| `stagecraft-control` | JSON-RPC control channel, discovery, MCP server |
| `stagecraft-ui` | the egui interface on the [Craft](https://github.com/storytold/craft-libs) framework |
| `stagecraft-app` | the `stagecraft` binary: app, server, CLI, MCP |
| `fixture-runtime` | evaluates a GDTF mode at given DMX levels: pose, beams, optics |
| `lighting-renderer` | GPU rendering of beams, haze and shadows, shared by the two apps below |
| `beamcraft` | the visualizer: MVR rigs, DMX input, looks, takes, PNG and MP4 export |
| `fixturecraft` | the GDTF viewer and editor |
| `craft-desktop` | macOS integration: opening files from Finder, recent documents |

The interface is part of the Craft family of apps and uses
[craft-libs](https://github.com/storytold/craft-libs) for docking, menus, theming and
settings. Design notes live in [`docs/`](docs/), decisions in
[`docs/spec/decisions.md`](docs/spec/decisions.md).

## License

[MIT](LICENSE). Bundled fonts, icons and other third-party material keep their own
licenses; see [`THIRD_PARTY.md`](THIRD_PARTY.md).
