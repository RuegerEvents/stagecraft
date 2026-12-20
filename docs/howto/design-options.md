# Present a choice of lighting and PA

Generate a sample project from the workspace root with a fresh destination.

```sh
cargo run -p stagecraft-core --example client_designs -- meeting.stagecraft
cargo run -p stagecraft-app -- meeting.stagecraft
```

Select the **Variants** tab beside Layers and Tags. If hidden, enable it in **Window → Variants**. Compare **Compact** with **Full**, then pick **Portal** under Lighting and **Tops** under PA. **Client choice** recalls that combination. The camera stays in place. In **File**, use **Export materials** for all equipment or **Export rentals** for items explicitly marked Rental.

## Build a group

Click **+** in the **Group** header, even with an empty plan. Enter a group name. If you have selected a rig, **Include selected objects** starts both options with that rig. Clear the checkbox to start empty. The two optional names default to A and B. **Create group** starts editing the copy. A linked set or row moves into the group as a unit. Independent groups can still share attachment points.

New standalone objects are shared. To limit one to the current option, select it and choose the group and active option in **Inspector → Variant**. Making a selection shared takes its current state across the alternatives. To copy an option, open its dropdown in the group row and choose **Duplicate active option…**. Click **+** next to **Saved combinations** to name the current combination. Reusing a name updates the combination.

Click a group name to inspect it. The Inspector lets you rename the group, rename each option, activate an option or select its objects. Renaming a group or option updates saved combinations.

Click a saved combination to apply and inspect it. Edit its name or choose a different option for any group in the Inspector. Each choice updates the saved combination and the scene. The check mark shows matching combinations. The highlighted row identifies the Inspector target. Deleting a combination keeps the displayed scene and supports Undo.

A missing support leaves the dependent object at its previous position. Pick its warning in **Variants** to select it. Check the mounting point before using the plan for setup. Geometry and attachments describe placement only.

## Remove an option or group

Select a group name. Use the × beside an option in the Inspector and choose a replacement for combinations using it. One option must remain. **Delete group** keeps the active objects shared and removes the other options. A saved combination that loses its last group is removed and its sheets follow the current selection. Undo restores the previous state.

To transfer selected objects directly to another active option, use **Inspector → Variant**. Confirm the transfer to preserve their current state and discard their previous versions in the source group. Independently assigned children keep their own group.

## Bind a sheet

Select a sheet in Sheets mode and click outside any viewport. Set **Combination** in the Inspector to a saved combination, or **Current selection** to follow the live scene. The binding applies to every viewport and to PDF and SVG export. Use `{combination}` in a title block to print the saved name.

## Use the library

The default layout places Library below Tools on the left. **View → Reset Layout** restores that arrangement. Search across categories or choose one in the dropdown. Use **+** for imports and set management.

Drag a full row into the plan or 3D view, including either half of Split view. A dropped truss is 2 m long and centered on the pointer. In plan, click the truss row to draw a custom length. A light dropped onto a truss or lighting stand follows its active variant. Dropping a speaker onto a compatible tripod or pole works the same way. Standalone objects start shared.

The Inspector edits dimensions, material source, mounts and rows. To use a manufacturer model, import it through **+**. Select the generic object and use **Replace with**. The source model is a separate object in the project. Remove it if it was only needed for the replacement.

**My sets** saves the selected hierarchy. Drag a named set to place a linked instance. Right-click a set to export it as JSON. Import it under the same name to publish a revision within another project. Select a member of an older instance and use **Preview set update** before accepting the changes. A different hierarchy requires a fresh placement.

For a row, mark the seed's material source before creation. Adjust count, centre spacing and direction under **Selection → Editable row**. Manual offsets are relative to the first member. When shortening, check the members marked for removal before applying.

Keep the editable project in StageCraft format. MVR carries the current design and exports catalog geometry as static meshes.

## Move equipment in 3D

Select (V) has no handles. Click to select and drag to orbit. Choose Move (M) to show world-axis arrows. With Move or Rotate, the first gesture on an unselected object only selects it. Start a new drag to edit it. Drag the red X, green Y or blue Z arrowhead with the trackpad to move along that axis. Drag the equipment itself to move at its current height. In front and side views, drag in the plane of the screen. Hold Option (Alt) when starting a drag to change height only. The grid setting controls the step size. Drag any selected object to move the selection together. Escape cancels the preview. Release inside the view to commit one undoable move.

Choose Rotate (R) to replace the arrows with rotation rings. Drag the ring matching the axis, or drag the object itself to turn around Z. The Inspector shows the resulting transform. Move (M) restores the arrows. Select (V) hides the handles.

Drag the background to orbit. Shift-drag or middle-drag pans. Dropping a new object on a platform can attach it to the deck. Moving an existing object preserves its parent.
