# A sheet for the director (Regie)

A plan with only the dimensions the director and stage management need, without
fixtures, labels or notes. It works with any document.

1. **Draw the dimensions.** Dimension tool (or ⌘K "Dimension"): pick two points.
   Give each a name in the Inspector ("wing 1", "rear wall"); with "Dimension names" on,
   the sheet prints "wing 1 1857".
2. **Tag them.** Click a dimension; Shift-click more. In the Inspector's Tags field type a
   tag, e.g. `regie`, and press Enter, or pick an existing tag from the suggestions while
   typing. The × on a tag removes it from the selected dimensions.
3. **Make the sheet.** The + in the status bar adds a sheet; add a plan viewport
   (⌘K "Add Viewport").
4. **Choose what it shows.** Select the viewport. In the Inspector: untick the tags and
   layers to leave out (e.g. `light`, `rigging`, `notes`; layers with the seating), tick
   `regie` under "Only dimensions tagged" and switch on "Dimension names".
5. **Keep them off the other sheets.** On the lighting plan's viewport untick `regie`
   under the shown tags: tagged dimensions are hidden there.
6. **Scale and crop**, then File > Export PDF (or `sheet.export_pdf {sheets: ["LB-R"]}`)
   for this sheet alone.

A second viewport on the same sheet can show another part (the hall at 1:125) with its
own dimension tag (`regie-hall`).

Over MCP/CLI the same: `dimension.set_tags {ids, add: ["regie"]}`, `viewport.update
{dimension_tags: ["regie"], dimension_names: true, hidden_tags: [...]}`.

## Include a lighting look

Save the scene in BeamCraft. In StageCraft, select a sheet and choose **Viewports → + → Beauty shot…**.
Open the saved `.beamcraft` file, select a look and camera, and choose **Place on sheet**.
**As saved** uses the levels or camera stored when the show was saved. BeamCraft
renders the saved geometry at 1920 × 1080 with four samples. The same file
picker also accepts a finished PNG or JPEG.

Drag the picture to move it. Corner handles change its frame and the picture
fits inside without stretching. The image is embedded in the StageCraft file
and travels with PDF and SVG exports. Changing the live rig or switching a
design option leaves that snapshot intact. Choose **Replace beauty shot…**
in the Inspector to render another saved state into the same frame.

For automation, run `beamcraft --sheet show.beamcraft` to list the looks and
cameras. Pass a JSON argument to render a still, for example
`beamcraft --sheet show.beamcraft '{"look":"Opening","camera":"Audience","path":"opening.png"}'`.
Use `viewport.create` with `view: "beauty_shot"`, `sheet` and `image_file` to
embed the result. Use `viewport.update` with `viewport` and `image_file` to replace it.
