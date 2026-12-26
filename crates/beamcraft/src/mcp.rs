//! MCP server for native BeamCraft rig control.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

use crate::Session;

fn tools() -> Vec<Value> {
    use craft_mcp_server::{Effect, tool};
    vec![
        tool(
            "fixture_mode",
            "Set local mode",
            "Switch the preview mode of the selected fixture and reset its faders. The original addresses are unchanged.",
            json!({"type":"object","properties":{"mode":{"type":"string"}},"required":["mode"]}),
            Effect::Edits,
        ),
        tool(
            "fixture_attach",
            "Load missing profile",
            "Supply a local GDTF for the selected untyped fixture in this session.",
            json!({"type":"object","properties":{"path":{"type":"string"},"mode":{"type":"string"}},"required":["path"]}),
            Effect::Files,
        ),
        tool(
            "rig_open",
            "Open rig",
            "Open an MVR rig or .beamcraft project.",
            json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}),
            Effect::Files,
        ),
        tool(
            "rig_inspect",
            "Inspect rig",
            "Show the scene overview and fixture UUIDs.",
            json!({"type":"object"}),
            Effect::ReadOnly,
        ),
        tool(
            "rig_materials",
            "List scenery materials",
            "List model keys, first surface values, placements and session overrides.",
            json!({"type":"object"}),
            Effect::ReadOnly,
        ),
        tool(
            "rig_set_material",
            "Edit scenery material",
            "Modify all instances of one model for this preview. Color is sRGB bytes. Reset restores original materials before other edits.",
            json!({"type":"object","properties":{"key":{"type":"string"},"color":{"type":"array","minItems":3,"maxItems":3,"items":{"type":"integer","minimum":0,"maximum":255}},
            "metallic":{"type":"number","minimum":0,"maximum":1},"roughness":{"type":"number","minimum":0,"maximum":1},"texture":{"type":"boolean"},"reset":{"type":"boolean"}},
            "required":["key"],"additionalProperties":false}),
            Effect::Edits,
        ),
        tool(
            "rig_frame_stage",
            "Stage view",
            "Frame the playing area from the audience in the preview window.",
            json!({"type":"object"}),
            Effect::Edits,
        ),
        tool(
            "rig_select",
            "Select fixture",
            "Select a fixture by UUID.",
            json!({"type":"object","properties":{"uuid":{"type":"string"}},"required":["uuid"]}),
            Effect::Edits,
        ),
        tool(
            "fixture_inspect",
            "Inspect fixture",
            "Inspect the selected fixture.",
            json!({"type":"object"}),
            Effect::ReadOnly,
        ),
        tool(
            "fixture_set",
            "Set channel",
            "Set a channel by zero-based logical index using its raw native integer value.",
            json!({"type":"object","properties":{"channel":{"type":"integer"},"value":{"type":"integer"}},"required":["channel","value"]}),
            Effect::Edits,
        ),
        tool(
            "fixture_preview",
            "Update preview settings",
            "Update preview rendering settings. All fields are optional. Exposure ranges from -4 to +4 EV. Other numeric controls range from 0 to 1.",
            json!({"type":"object","properties":{"mode":{"type":"string","enum":["focus","live","studio"]},"haze":{"type":"number","minimum":0,"maximum":1},"wisps":{"type":"number","minimum":0,"maximum":1},"turbulence":{"type":"number","minimum":0,"maximum":1},"speed":{"type":"number","minimum":0,"maximum":1},"exposure_ev":{"type":"number","minimum":-4,"maximum":4},"glare":{"type":"number","minimum":0,"maximum":1},"bloom":{"type":"number","minimum":0,"maximum":1},"fill":{"type":"number","minimum":0,"maximum":1},"flare":{"type":"number","minimum":0,"maximum":1},"shadows":{"type":"boolean"},"reflections":{"type":"number","minimum":0,"maximum":1},"roughness":{"type":"number","minimum":0,"maximum":1},"ambient":{"type":"number","minimum":0,"maximum":1}}}),
            Effect::Edits,
        ),
        tool(
            "fixture_defaults",
            "Reset fixture",
            "Restore the selected fixture's defaults.",
            json!({"type":"object"}),
            Effect::Edits,
        ),
        tool(
            "dmx_status",
            "DMX status",
            "Read-only DMX monitor showing status, source, and interfaces. Optionally include channel values for the rig universe.",
            json!({"type":"object","properties":{"universe":{"type":"integer","minimum":1}}}),
            Effect::ReadOnly,
        ),
        tool(
            "dmx_start",
            "Start DMX receiver",
            "Start a receiver only. interface is a local IPv4 address (default 0.0.0.0); preview is ignore (default), include, or only. routes must be non-empty. Each route maps protocol artnet or sacn, wire universe, and rig universe (starting at 1); Art-Net Port-Address is 0-32767 and sACN universe is 1-63999. Optional source pins the source IPv4 address.",
            json!({"type":"object","properties":{"interface":{"type":"string","format":"ipv4"},"preview":{"type":"string","enum":["ignore","include","only"],"default":"ignore"},"routes":{"type":"array","minItems":1,"items":{"type":"object","properties":{"protocol":{"type":"string","enum":["artnet","sacn"]},"wire":{"type":"integer"},"rig":{"type":"integer","minimum":1},"source":{"type":"string","format":"ipv4"}},"required":["protocol","wire","rig"]}}},"required":["routes"]}),
            Effect::Edits,
        ),
        tool(
            "dmx_stop",
            "Stop DMX receiver",
            "Stop DMX input and restore local faders.",
            json!({"type":"object"}),
            Effect::Edits,
        ),
    ]
}

struct BeamTools<F>(F);
impl<F: FnMut(&str, &Value) -> Result<Value, String>> craft_mcp_server::Tools for BeamTools<F> {
    fn instructions(&self) -> String {
        "Open an MVR with rig_open, inspect fixtures with rig_inspect, select by UUID using rig_select, then inspect, set channels, preview, or restore defaults. Use dmx_status to monitor input; dmx_start receives Art-Net or sACN according to explicit wire-to-rig routes; dmx_stop restores local faders.".to_owned()
    }
    fn list(&mut self) -> Vec<Value> {
        tools().into_iter().chain(crate::show_tools::tools()).collect()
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

pub fn serve(session: &mut Session, reader: impl BufRead, writer: impl Write) -> std::io::Result<()> {
    serve_with(|name, args| session.execute(name, args), reader, writer)
}

pub fn serve_with(
    call: impl FnMut(&str, &Value) -> Result<Value, String>,
    reader: impl BufRead,
    writer: impl Write,
) -> std::io::Result<()> {
    let info = craft_mcp_server::Info {
        name: "beamcraft",
        title: "BeamCraft",
        version: env!("CARGO_PKG_VERSION"),
        max_line: 16 << 20,
    };
    craft_mcp_server::Server::new(info, BeamTools(call)).serve(reader, writer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn lists_rig_tools() {
        let mut output = Vec::new();
        serve_with(
            |_, _| Ok(json!({})),
            Cursor::new("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n"),
            &mut output,
        )
        .unwrap();
        let output = String::from_utf8(output).unwrap();
        for name in [
            "fixture_attach",
            "fixture_mode",
            "rig_open",
            "rig_inspect",
            "rig_select",
            "rig_frame_stage",
            "fixture_inspect",
            "fixture_set",
            "fixture_preview",
            "fixture_defaults",
            "dmx_status",
            "dmx_start",
            "dmx_stop",
            "render_png",
            "render_video",
            "render_status",
            "render_cancel",
            "render_estimate",
            "take_record",
            "take_play",
        ] {
            assert!(output.contains(name), "missing {name}: {output}");
        }
    }
}
