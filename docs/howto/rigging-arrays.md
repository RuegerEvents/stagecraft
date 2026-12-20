# Attachments, arrays and mass labels

## Compare two designs

From the repository root, generate a fresh project and open it.

```sh
cargo run -p stagecraft-core --example array_designs -- array-study.stagecraft
cargo run -p stagecraft-app -- array-study.stagecraft
```

Open **Variants** and compare **Stacked** with **Flown**. Each side has three generic cabinets. The stacked layout uses a sub, distance pole and stack adapter on each side. The flown layout keeps the subs and replaces the poles and adapters with flying frames on the front truss. The rear truss gives you a second target for testing Rehang.

The example uses invented masses to demonstrate the software. The front truss has 48 kg own mass. Four fixtures contribute 84 kg. The two flown arrays add 43 kg each, so the two sheets show totals of 132 kg and 218 kg. No connection between adjacent truss pieces is inferred from proximity.

## Mount and move

Drop equipment from **Library** onto a compatible support in plan or 3D. Select it and choose **Move**. A fixture on a truss or batten slides along the support. A pole-mounted box follows the pole. Props on a deck stay within the deck footprint. A new standalone object starts shared across options.

Use **Station** in the Inspector to enter a precise location in project units. A truss measures from the start, a batten or T-bar from its centre. Use **Rehang…** in the Inspector or right-click menu to choose another support. Review the destination, attachment position and mass change, then click **Attach**. **Detach** keeps the current world pose and removes the old load contribution. Undo restores the previous connection.

An imported model without a calibrated socket can be positioned manually before saving its socket. A missing or offset mount is flagged for review. Existing positions are preserved on open. The command `mount.report` lists constraints and warnings.

## Edit a line array

Search the library for **array**. Choose a generic 8″, 10″ or 12″ profile and drop it onto a truss, batten, subwoofer or pole. A free placement starts on a stack adapter. Use **Edit array…** in the Inspector or right-click menu.

- Set model, count, tilt at the support end, mass per cabinet and hardware mass.
- The side elevation numbers cabinets from top to bottom. Select a joint or drag it horizontally. For four cabinets there are three joint angles. **Apply angle to all joints** copies the selected angle.
- Save a named preset with **+** and reuse it in the same project. Presets retain the destination mount and horizontal aim. To transfer an entire stack between projects, save the sub and its attached components as a linked set.
- Adjust horizontal aim independently with the rotation control. Rehanging an array keeps cabinet order and adjusts the reference tilt when the supported end changes. Enter the new hardware mass after a change of support type.

## Read the load view

Use the weight icon in the status bar to toggle mass labels on the plan. In Sheets mode the toggle belongs to the current sheet. Bind each sheet to a saved combination in the Inspector. Labels are exported in PDF and SVG plan viewports.

Select a truss to see own mass, attached mass, total and attachment stations. The **?** marker means a mass is missing. Known components remain in the subtotal. Hidden branches still contribute to a visible parent's mass. A marker can appear without text in a crowded viewport. Use the Inspector or `load.report` for the detailed values. Avoid adding nested totals together.

The generic shapes and angle ranges describe a visualization. Mass labels do not establish rigging compatibility, support reactions, stability, deflection or load capacity.
