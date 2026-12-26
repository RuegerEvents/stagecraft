//! MCP tool descriptions for BeamCraft show sessions.
use craft_mcp_server::{Effect, tool};
use serde_json::{Value, json};

pub fn tools() -> Vec<Value> {
    let vector = |description: &str| {
        json!({
            "type": "array", "description": description,
            "minItems": 3, "maxItems": 3, "items": {"type": "number"}
        })
    };
    let schema = |properties, required: &[&str]| json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false});
    let number = |description: &str| json!({"type": "number", "description": description});
    let pixels = json!({"type": "integer", "minimum": 64, "maximum": 4096});
    let name = json!({"type": "string"});
    let named = schema(json!({"name": name}), &["name"]);
    let recall = schema(
        json!({
            "name": name,
            "seconds": {"type": "number", "minimum": 0, "maximum": 120, "description": "Transition time in seconds"}
        }),
        &["name"],
    );
    let index = json!({"type": "integer", "minimum": 0, "description": "Zero-based stage object index"});
    let position = vector("Stage position [x, y, z] in millimetres");
    let target = vector("Projector aim point [x, y, z] in millimetres");
    let height = number("Height in millimetres");
    let width = number("Width in millimetres");
    let yaw = number("Yaw in degrees");
    let brightness = json!({"type": "number", "minimum": 0, "maximum": 5});
    let quality = json!({"type": "string", "enum": ["preview", "offline", "maximum"]});

    let video = json!({
        "width": {"type":"integer","minimum":64,"maximum":4096,"multipleOf":2,"default":1920},
        "height": {"type":"integer","minimum":64,"maximum":4096,"multipleOf":2,"default":1080},
        "fps": {"type": "integer", "minimum": 1, "maximum": 60, "default": 25},
        "duration": {"type": "number", "exclusiveMinimum": 0, "maximum": 3600, "description": "Defaults to 10 seconds, or to the rest of the recording"},
        "quality": quality,
        "looks": {"type": "array", "items": {"type": "string"}, "description": "Ordered names of stored lighting looks"},
        "cameras": {"type": "array", "items": {"type": "string"}, "description": "Ordered names of stored camera views"},
        "loop": {"type": "boolean", "default": false},
        "take": {"type": "string", "description": "Recorded DMX input to play instead of looks"},
        "start": {"type": "number", "minimum": 0, "default": 0, "description": "Start within the recording in seconds"},
        "recorded_camera": {"type": "boolean", "default": true, "description": "Follow the camera recorded with the take unless cameras are given"}
    });
    let mut video_file = video.clone();
    video_file["path"] = json!({"type": "string"});
    video_file["overwrite"] = json!({"type": "boolean"});

    vec![
        tool(
            "show_info",
            "Inspect show",
            "Inspect the current show session, stored looks and cameras, stage objects and fog settings.",
            schema(json!({}), &[]),
            Effect::ReadOnly,
        ),
        tool(
            "show_save",
            "Save show",
            "Save the current show to a local file.",
            schema(json!({"path": {"type": "string"}, "overwrite": {"type": "boolean"}}), &["path"]),
            Effect::Files,
        ),
        tool("look_store", "Store look", "Store the current lighting look under a name.", named.clone(), Effect::Edits),
        tool(
            "look_recall",
            "Recall look",
            "Recall a named lighting look with an optional fade.",
            recall.clone(),
            Effect::Edits,
        ),
        tool("look_delete", "Delete look", "Delete a stored lighting look by name.", named.clone(), Effect::Edits),
        tool(
            "camera_store",
            "Store camera",
            "Store the current camera view under a name.",
            named.clone(),
            Effect::Edits,
        ),
        tool(
            "camera_recall",
            "Recall camera",
            "Recall a named camera view with an optional transition.",
            recall,
            Effect::Edits,
        ),
        tool("camera_delete", "Delete camera", "Delete a stored camera view by name.", named.clone(), Effect::Edits),
        tool(
            "camera_set",
            "Set camera",
            "Set the preview camera pose and field of view.",
            schema(
                json!({
                    "target": vector("Camera orbit target [x, y, z] in millimetres"),
                    "yaw": yaw,
                    "pitch": {"type": "number", "minimum": -89, "maximum": 89, "description": "Pitch in degrees"},
                    "distance": {"type": "number", "minimum": 10, "maximum": 500000, "description": "Distance from target in millimetres"},
                    "fov": {"type": "number", "minimum": 5, "maximum": 120, "description": "Field of view in degrees"}
                }),
                &["target", "yaw", "pitch", "distance", "fov"],
            ),
            Effect::Edits,
        ),
        tool(
            "render_png",
            "Render PNG",
            "Render the current show and camera to a local PNG. Quality defaults to offline. Explicit quality overrides the legacy offline flag.",
            schema(
                json!({
                    "path": {"type": "string"},
                    "width": pixels,
                    "height": pixels,
                    "quality": quality,
                    "offline": {"type": "boolean"},
                    "overwrite": {"type": "boolean"}
                }),
                &["path"],
            ),
            Effect::Files,
        ),
        tool(
            "render_video",
            "Render video",
            "Start an asynchronous silent H.264 MP4 export with FFmpeg. Keep this MCP session open. Default quality is maximum. Choose even dimensions (default 1920 × 1080). Use render_status to check progress and render_cancel to stop the current export. Track names are sampled evenly across the duration; absent or empty tracks use the current look or camera. Set loop to wrap tracks back to their first entry.",
            schema(video_file, &["path"]),
            Effect::Files,
        ),
        tool(
            "render_estimate",
            "Estimate video export",
            "Measure a few frames to estimate the duration of an export. Takes the options of render_video without path. Runs in the background; read estimate from render_status.",
            schema(video, &[]),
            Effect::ReadOnly,
        ),
        tool(
            "take_record",
            "Record DMX input",
            "Record the running DMX input and the camera into the show. Start input with dmx_start first. Omit name for the next free one.",
            schema(json!({"name": name}), &[]),
            Effect::Edits,
        ),
        tool(
            "take_stop",
            "Stop recording or playback",
            "Store the running recording, or stop playback and restore the local levels.",
            schema(json!({}), &[]),
            Effect::Edits,
        ),
        tool(
            "take_play",
            "Play recording",
            "Play a recording in the preview. DMX input must be stopped.",
            named.clone(),
            Effect::Edits,
        ),
        tool(
            "take_rename",
            "Rename recording",
            "Rename a recording.",
            schema(json!({"name": name, "to": name}), &["name", "to"]),
            Effect::Edits,
        ),
        tool("take_delete", "Delete recording", "Delete a recording by name.", named, Effect::Edits),
        tool(
            "render_status",
            "Render status",
            "Get the status of the current video export.",
            schema(json!({}), &[]),
            Effect::ReadOnly,
        ),
        tool(
            "render_cancel",
            "Cancel render",
            "Cancel the current video export.",
            schema(json!({}), &[]),
            Effect::Edits,
        ),
        tool(
            "stage_add",
            "Add stage object",
            "Add a person, LED wall, or projector. Walls and projectors can use a local media file.",
            schema(
                json!({
                    "kind": {"type": "string", "enum": ["person", "wall", "projector"]},
                    "position": position,
                    "height": height,
                    "width": width,
                    "yaw": yaw,
                    "brightness": brightness,
                    "path": {"type": "string", "description": "Local image or video file"},
                    "target": target
                }),
                &["kind", "position"],
            ),
            Effect::Files,
        ),
        tool(
            "stage_update",
            "Update stage object",
            "Edit the supplied fields for a stage object by index.",
            schema(
                json!({
                    "index": index,
                    "position": position,
                    "height": height,
                    "width": width,
                    "yaw": yaw,
                    "brightness": brightness,
                    "target": target
                }),
                &["index"],
            ),
            Effect::Edits,
        ),
        tool(
            "stage_remove",
            "Remove stage object",
            "Remove a stage object by index.",
            schema(json!({"index": index}), &["index"]),
            Effect::Edits,
        ),
        tool(
            "fog_set",
            "Set fog",
            "Adjust the wind vector or assign fixture channels to haze and fog sources.",
            schema(
                json!({
                    "wind": vector("Wind velocity [x, y, z] in metres per second"),
                    "sources": {
                        "type": "array",
                        "items": schema(
                            json!({
                                "uuid": {"type": "string", "description": "Fixture UUID"},
                                "channel": {"type": "integer", "minimum": 0, "description": "Zero-based emission channel index"},
                                "kind": {"type": "string", "enum": ["haze", "fog"]},
                                "fan": {"type": "integer", "minimum": 0, "description": "Zero-based fan channel index"}
                            }),
                            &["uuid", "channel"]
                        )
                    }
                }),
                &[],
            ),
            Effect::Edits,
        ),
    ]
}
