//! MCP server for the fixture editor.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

use crate::Session;

fn tools() -> Vec<Value> {
    use craft_mcp_server::{Effect, tool};
    vec![
        tool(
            "fixture_open",
            "Open fixture",
            "Open a fixture file. Set discard to true to discard unsaved changes.",
            json!({"type":"object","properties":{"path":{"type":"string"},"discard":{"type":"boolean","default":false}},"required":["path"]}),
            Effect::Files,
        ),
        tool(
            "fixture_mode",
            "Set mode",
            "Select a fixture mode.",
            json!({"type":"object","properties":{"mode":{"type":"string"}},"required":["mode"]}),
            Effect::Edits,
        ),
        tool(
            "fixture_set",
            "Set channel",
            "Set a channel by its zero-based logical UI index. Value is an integer at raw native resolution (for example 0..65535).",
            json!({"type":"object","properties":{"channel":{"type":"integer"},"value":{"type":"integer"}},"required":["channel","value"]}),
            Effect::Edits,
        ),
        tool(
            "fixture_defaults",
            "Reset preview channels",
            "Restore the DMX defaults of the active mode without editing the profile.",
            json!({"type":"object"}),
            Effect::Edits,
        ),
        tool(
            "fixture_inspect",
            "Inspect fixture",
            "Inspect the current fixture state.",
            json!({"type":"object"}),
            Effect::ReadOnly,
        ),
        tool(
            "fixture_tree",
            "Fixture tree",
            "List element indices, hierarchy, and attributes. Element indices are zero-based and refresh after structural edits.",
            json!({"type":"object","properties":{"tag":{"type":"string"}}}),
            Effect::ReadOnly,
        ),
        tool(
            "fixture_model_inspect",
            "Inspect model measurements",
            "List editable measurement keys and millimetres, the current revision and pending review. X is width, Y depth, Z up. Geometry translations are local to the parent. measured_head uses positive distances down from the mount.",
            json!({"type":"object","properties":{"filter":{"type":"string","description":"Optional case-insensitive substring in key or label, e.g. Beam or model:Base."}}}),
            Effect::ReadOnly,
        ),
        tool(
            "fixture_model_propose",
            "Propose model dimensions",
            "Stage measurements from the chat for human review and a 3D preview. Use exact keys and revision from fixture_model_inspect. Send dimensions only. Mark inferred photo values as estimate and cite the source or assumption. Omitted values remain unchanged.",
            json!({"type":"object","properties":{"revision":{"type":"integer"},"measurements":{"type":"array","minItems":1,
                "items":{"type":"object","properties":{"key":{"type":"string"},"mm":{"type":"number"},"basis":{"type":"string","enum":["drawing","measured","estimate"]},"source":{"type":"string","maxLength":512},"enabled":{"type":"boolean","default":true}},"required":["key","mm","basis","source"],"additionalProperties":false}}},"required":["revision","measurements"]}),
            Effect::Edits,
        ),
        tool(
            "fixture_model_apply",
            "Accept measurements",
            "Commit the reviewed proposal in one undo step. Use the latest proposal id after review.",
            json!({"type":"object","properties":{"id":{"type":"integer"}},"required":["id"]}),
            Effect::Edits,
        ),
        tool(
            "fixture_model_discard",
            "Discard measurements",
            "Dismiss the pending proposal without editing the fixture.",
            json!({"type":"object","properties":{"id":{"type":"integer"}},"required":["id"]}),
            Effect::Edits,
        ),
        tool(
            "fixture_transform",
            "Transform geometry",
            "Apply a relative local transform before DMX motion. Use move_mm or rotate_deg along x, y or z. For an Axis, pivot=true adjusts the joint frame while preserving the neutral mesh pose. One undo step.",
            json!({"type":"object","properties":{
                "node":{"type":"integer"},"revision":{"type":"integer"},
                "axis":{"type":"string","enum":["x","y","z"]},
                "move_mm":{"type":"number"},"rotate_deg":{"type":"number"},
                "pivot":{"type":"boolean","default":false}},
                "required":["node","axis"]}),
            Effect::Edits,
        ),
        tool(
            "fixture_edit",
            "Edit fixture",
            "Edit an element by zero-based index. Actions: set (default), duplicate, remove, add. Existing attributes use exact XML spelling. Indices refresh after structural edits.",
            json!({"type":"object","properties":{"node":{"type":"integer"},"action":{"type":"string","enum":["set","duplicate","remove","add"],"default":"set"},"attributes":{"type":"object","additionalProperties":{"type":"string"}},"tag":{"type":"string","description":"Child tag for add"},"revision":{"type":"integer","description":"Optional revision guard from fixture_tree"}},"required":["node"]}),
            Effect::Edits,
        ),
        tool(
            "fixture_new",
            "New fixture",
            "Create a fixture from a template. Set discard to true to discard unsaved changes.",
            json!({"type":"object","properties":{"template":{"type":"string","enum":["moving_head","measured_head","spectrum","dimmer"]},"discard":{"type":"boolean","default":false}},"required":["template"]}),
            Effect::Replaces,
        ),
        tool(
            "fixture_validate",
            "Validate fixture",
            "Validate the current fixture.",
            json!({"type":"object"}),
            Effect::ReadOnly,
        ),
        tool("fixture_undo", "Undo", "Undo the last fixture edit.", json!({"type":"object"}), Effect::Edits),
        tool("fixture_redo", "Redo", "Redo the last undone fixture edit.", json!({"type":"object"}), Effect::Edits),
        tool(
            "fixture_export",
            "Export fixture",
            "Export the current fixture to a path. Existing files are protected unless overwrite is true.",
            json!({"type":"object","properties":{"path":{"type":"string"},"overwrite":{"type":"boolean","default":false}},"required":["path"]}),
            Effect::Files,
        ),
        tool(
            "fixture_preview",
            "Update preview settings",
            "Update preview rendering settings. All fields are optional. Exposure ranges from -4 to +4 EV. Other numeric controls range from 0 to 1.",
            json!({"type":"object","properties":{
                "mode":{"type":"string","enum":["focus","live","studio"]},
                "haze":{"type":"number","minimum":0,"maximum":1},
                "wisps":{"type":"number","minimum":0,"maximum":1},
                "turbulence":{"type":"number","minimum":0,"maximum":1},
                "speed":{"type":"number","minimum":0,"maximum":1},
                "exposure_ev":{"type":"number","minimum":-4,"maximum":4},"glare":{"type":"number","minimum":0,"maximum":1},"bloom":{"type":"number","minimum":0,"maximum":1},"fill":{"type":"number","minimum":0,"maximum":1},"flare":{"type":"number","minimum":0,"maximum":1},
                "shadows":{"type":"boolean"},
                "reflections":{"type":"number","minimum":0,"maximum":1},
                "roughness":{"type":"number","minimum":0,"maximum":1},"ambient":{"type":"number","minimum":0,"maximum":1}
            }}),
            Effect::Edits,
        ),
    ]
}

struct FixtureTools<F>(F);

impl<F: FnMut(&str, &Value) -> Result<Value, String>> craft_mcp_server::Tools for FixtureTools<F> {
    fn instructions(&self) -> String {
        "Control fixtures with fixture_open, fixture_new, fixture_tree, fixture_transform, fixture_edit, fixture_validate, fixture_undo, fixture_redo, and fixture_export, plus fixture_mode, fixture_set, fixture_preview, and fixture_inspect. For photos and drawings read measurements in chat, then fixture_model_inspect and fixture_model_propose. For a new moving head use fixture_new with template measured_head. Leave the proposal open for review unless asked to apply it. Element indices are zero-based and refresh after structural edits. Channel indices are zero-based logical UI indices; values use raw native resolution.".to_owned()
    }

    fn list(&mut self) -> Vec<Value> {
        tools()
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        match (self.0)(name, args) {
            Ok(value) => craft_mcp_server::text_result(
                serde_json::to_string_pretty(&value).expect("JSON value serializes"),
                false,
            ),
            Err(error) => craft_mcp_server::text_result(error, true),
        }
    }
}

/// Serve MCP over newline-delimited JSON-RPC until the reader closes.
pub fn serve(session: &mut Session, reader: impl BufRead, writer: impl Write) -> std::io::Result<()> {
    serve_with(|name, args| session.execute(name, args), reader, writer)
}

pub fn serve_with(
    call: impl FnMut(&str, &Value) -> Result<Value, String>,
    reader: impl BufRead,
    writer: impl Write,
) -> std::io::Result<()> {
    let info = craft_mcp_server::Info {
        name: "fixturecraft",
        title: "FixtureCraft",
        version: env!("CARGO_PKG_VERSION"),
        max_line: 16 << 20,
    };
    craft_mcp_server::Server::new(info, FixtureTools(call)).serve(reader, writer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn lists_tools_and_inspects_fixture() {
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"fixture_inspect\",\"arguments\":{}}}\n"
        );
        let mut output = Vec::new();
        serve(&mut Session::demo(), Cursor::new(input), &mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("fixture_open"));
        assert!(output.contains("fixture_inspect"));
        assert!(output.contains("fixture_preview"));
        for name in [
            "fixture_tree",
            "fixture_defaults",
            "fixture_model_propose",
            "fixture_model_inspect",
            "fixture_model_apply",
            "fixture_model_discard",
            "fixture_transform",
            "fixture_edit",
            "fixture_new",
            "fixture_validate",
            "fixture_undo",
            "fixture_redo",
            "fixture_export",
        ] {
            assert!(output.contains(name), "missing {name}: {output}");
        }
        assert!(output.contains("Bench Spot"), "{output}");
    }

    #[test]
    fn preview_partial_updates_are_atomic_and_returned() {
        let mut session = Session::demo();
        let response = session
            .execute(
                "fixture_preview",
                &json!({"mode":"studio","haze":0.4,"shadows":true,"reflections":0.6,"roughness":0.25,"ambient":0.4}),
            )
            .unwrap();
        assert_eq!(response["preview"]["mode"], "studio");
        assert_eq!(response["preview"]["haze"], json!(0.4f32));
        assert_eq!(response["preview"]["shadows"], true);
        assert_eq!(response["preview"]["reflections"], json!(0.6f32));
        assert_eq!(response["preview"]["roughness"], json!(0.25f32));
        assert_eq!(response["preview"]["ambient"], json!(0.4f32));
        let response = session.execute("fixture_preview", &json!({"exposure_ev":-1.5})).unwrap();
        assert_eq!(response["preview"]["exposure_ev"], -1.5);
        assert_eq!(response["preview"]["ambient"], json!(0.4f32));
        let edited = session.execute("fixture_preview", &json!({"fill":0.18,"flare":0.3,"bloom":0.2})).unwrap();
        assert_eq!(edited["preview"]["glare"], json!(0.2f32));
        assert_eq!(edited["preview"]["flare"], json!(0.3f32));
        assert_eq!(edited["preview"]["fill"], json!(0.18f32));
        session.execute("fixture_preview", &edited["preview"]).unwrap();
        let before = session.preview;
        for invalid in [json!({"bloom":0.1,"glare":0.8}), json!({"fill":-0.1}), json!({"bloom":0.9,"flare":2.0})] {
            assert!(session.execute("fixture_preview", &invalid).is_err());
            assert_eq!(session.preview, before);
        }
        assert!(session.execute("fixture_preview", &json!({"ambient":1.1})).is_err());
        assert!(session.execute("fixture_preview", &json!({"exposure_ev":5,"haze":0.1})).is_err());
        assert!(session.execute("fixture_preview", &json!({"glare":0.9,"unknown":1})).is_err());
        assert_eq!(session.preview, before);
        assert!(session.execute("fixture_preview", &json!({"haze":0.0,"speed":1.1})).is_err());
        assert_eq!(session.preview, before);
    }
}
