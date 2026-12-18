//! Structural and DMX checks needed for a usable preview and export.
//! Existing importer warnings remain visible separately.
use stagecraft_gdtf::{Gdtf, GeometryKind};
use std::collections::{BTreeMap, HashSet};

pub(crate) fn errors(file: &Gdtf, original: Option<&Gdtf>) -> Vec<String> {
    let f = &file.fixture;
    let mut errors = Vec::new();
    if f.name.trim().is_empty() || f.manufacturer.trim().is_empty() {
        errors.push("Enter both manufacturer and fixture name.".into());
    }
    if uuid::Uuid::parse_str(&f.fixture_type_id).is_err() {
        errors.push("FixtureTypeID must be a UUID.".into());
    }
    if f.modes.is_empty() {
        errors.push("Add a DMX mode.".into());
    }
    let mut modes = HashSet::new();
    for root in &f.geometries {
        root.walk(&mut |g| {
            if let Some(model) = &g.model
                && f.model(model).is_none()
            {
                errors.push(format!("{} refers to missing model {model}", g.name));
            }
            if let GeometryKind::Reference { geometry, .. } = &g.kind
                && f.top_geometry(geometry).is_none()
            {
                errors.push(format!("{} refers to missing geometry {geometry}", g.name));
            }
        });
    }
    for mode in &f.modes {
        let name = mode.name.trim();
        if name.is_empty() || !modes.insert(name) {
            errors.push(format!("Empty or duplicate mode name ‘{name}’"));
        }
        if f.top_geometry(&mode.geometry).is_none() {
            errors.push(format!("{name} needs a root geometry"));
        }
        if mode.channels.is_empty() {
            errors.push(format!("{name} has no DMX channels"));
        }
        let resolved = stagecraft_gdtf::dmx::resolve_mode(f, mode);
        let mut occupied = BTreeMap::new();
        for channel in &resolved.channels {
            for &slot in &channel.offsets {
                if !(1..=512).contains(&slot) {
                    errors.push(format!("{name} · {} uses slot {slot} outside 1–512", channel.name()));
                }
                if let Some(other) = occupied.insert((channel.dmx_break, slot), channel.name()) {
                    errors.push(format!(
                        "{name} · {}.{slot} is used by {other} and {}",
                        channel.dmx_break,
                        channel.name()
                    ));
                }
            }
        }
        let source_mode = original.and_then(|g| g.fixture.mode(&mode.name));
        for (index, ch) in mode.channels.iter().enumerate() {
            let label = format!("{name} · {} · {}", ch.geometry, ch.attribute());
            let width = ch.offsets.len().max(1);
            if width > 4 {
                errors.push(format!("{label} has more than four offsets"));
            }
            if f.find_geometry(&ch.geometry).is_none() {
                errors.push(format!("{label} references a missing geometry"));
            }
            if ch.logical_channels.is_empty() {
                errors.push(format!("{label} needs a logical channel"));
            }
            if let Some(path) = &ch.initial_function
                && !ch.logical_channels.iter().any(|l| {
                    l.functions.iter().enumerate().any(|(i, f)| {
                        let name =
                            if f.name.is_empty() { format!("{} {}", f.attribute, i + 1) } else { f.name.clone() };
                        path == &format!("{}_{}.{}.{}", ch.geometry, ch.attribute(), l.attribute, name)
                    })
                })
            {
                errors.push(format!("{label} has an unresolved initial function"));
            }
            for (slot, logical) in ch.logical_channels.iter().enumerate() {
                // Older profiles may leave a logical function implicit. Allow
                // preserving this while editing a model, never dropping the
                // last explicit function from an otherwise complete channel.
                if logical.functions.is_empty()
                    && !source_mode
                        .and_then(|m| m.channels.get(index))
                        .filter(|c| c.geometry == ch.geometry && c.offsets == ch.offsets && c.dmx_break == ch.dmx_break)
                        .and_then(|c| c.logical_channels.get(slot))
                        .is_some_and(|l| l.attribute == logical.attribute && l.functions.is_empty())
                {
                    errors.push(format!("{label} needs a channel function"));
                }
                let mut last = None;
                for fun in &logical.functions {
                    let wheel = fun.wheel.as_ref().and_then(|n| f.wheels.iter().find(|w| w.name.trim() == n.trim()));
                    if let Some(w) = &fun.wheel
                        && wheel.is_none()
                    {
                        errors.push(format!("{label} refers to missing wheel {w}"));
                    }
                    let value = |s: &str| if s.is_empty() { Some(0) } else { fixture_runtime::dmx(s, 4) };
                    if value(&fun.default).is_none() {
                        errors.push(format!("{label} · {} has an invalid default", fun.name));
                    }
                    let start = value(&fun.dmx_from);
                    if start.is_none() || (last >= start && last.is_some() && fun.mode_master.is_none()) {
                        errors.push(format!("{label} · {} needs a valid, increasing DMX start", fun.name));
                    }
                    last = if fun.mode_master.is_none() { start } else { None };
                    let mut previous = None;
                    for set in &fun.sets {
                        let at = value(&set.dmx_from);
                        if at.is_none() || at <= previous || at < start {
                            errors.push(format!("{label} · {} has an invalid set range", set.name));
                        }
                        previous = at;
                        if let (Some(w), Some(slot)) = (wheel, set.wheel_slot_index)
                            && slot as usize > w.slots.len()
                        {
                            errors.push(format!("{label} · {} refers to missing wheel slot {slot}", set.name));
                        }
                    }
                }
            }
        }
    }
    errors
}
