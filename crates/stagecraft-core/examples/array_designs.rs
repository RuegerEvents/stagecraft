//! Two illustrative audio layouts with the same cabinets. All masses are sample data.
use serde_json::{Value, json};
use stagecraft_core::{Engine, Id, load};
use std::path::PathBuf;
fn main() {
    let path = PathBuf::from(std::env::args_os().nth(1).expect("supply a new .stagecraft file"));
    assert!(!path.exists(), "refusing to overwrite an existing project");
    let mut engine = Engine::new();
    let mut run = |cmd: &str, args: Value| engine.execute(cmd, args).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    run("doc.set_meta", json!({"project":"Array study · Illustrative masses only"}));
    let rail = run("truss.create", json!({"name":"Front","start":[-4800,0,4900],"end":[4800,0,4900]}))["id"].clone();
    let back =
        run("truss.create", json!({"name":"Rear","start":[-3600,3400,4900],"end":[3600,3400,4900]}))["id"].clone();
    run("platform.create", json!({"name":"Stage","position":[0,1800,0],"width":6000,"depth":3400,"height":450}));
    let profile = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/gdtf/StageCraft Demo@Spot 300.gdtf");
    run("gdtf.import", json!({"path":profile}));
    for (i, x) in [2400, 4000, 5600, 7200].iter().enumerate() {
        run(
            "fixture.create",
            json!({"parent":rail,"position":[x,0,-145],"fid":i+1,"gdtf":"StageCraft Demo@Spot 300","address":1+32*i}),
        );
    }
    let mut stacks = vec![];
    let mut subs = vec![];
    for (side, x, yaw) in [("Left", -3800, 12), ("Right", 3800, -12)] {
        let sub =
            run("prop.create", json!({"preset":"sub","name":format!("Sub {side}"),"position":[x,0,0]}))["id"].clone();
        let pole =
            run("prop.create", json!({"preset":"pole","name":format!("Pole {side}"),"parent":sub}))["id"].clone();
        run("load.set_weight", json!({"ids":[sub],"weight_kg":48}));
        run("load.set_weight", json!({"ids":[pole],"weight_kg":3}));
        let array=run("array.create",json!({"parent":pole,"name":format!("Array {side}"),"model":"array8","count":3,"yaw":yaw,"tilt":5,"splay":[2,3],"cabinet_kg":12,"hardware_kg":4}))["id"].clone();
        run("object.set_attrs", json!({"ids":[sub,pole,array],"attrs":{"source":"rental"}}));
        if x < 0 {
            run("assembly.save", json!({"name":"Stack · 3 × 8″","ids":[sub]}));
        }
        stacks.push((pole, array, x + 4800));
        subs.push(sub);
    }
    run("variant.create", json!({"group":"PA","ids":subs,"original":"Stacked","name":"Flown"}));
    for (pole, array, along) in &stacks {
        run("array.rehang", json!({"id":array,"parent":rail,"along":along}));
        run("array.update", json!({"id":array,"tilt":4,"hardware_kg":7}));
        run("object.delete", json!({"ids":[pole]}));
    }
    for choice in ["Stacked", "Flown"] {
        run("variant.switch", json!({"group":"PA","name":choice}));
        run("variant.save", json!({"name":choice}));
        let sheet = run(
            "sheet.create",
            json!({"name":choice,"paper":"a3","orientation":"landscape","combination":choice,"loads":true}),
        )["id"]
            .clone();
        for (view, y) in [("plan", 213), ("front", 88)] {
            run("viewport.create", json!({"sheet":sheet,"view":view,"scale":50,"position":[160,y]}));
        }
    }
    run("doc.save", json!({"path":path}));
    let mut check = Engine::open(path).unwrap();
    let rail: Id = serde_json::from_value(rail).unwrap();
    for (choice, expected) in [("Stacked", 84.), ("Flown", 170.)] {
        check.execute("variant.apply", json!({"name":choice})).unwrap();
        let mass = load::load_of(check.doc(), rail);
        assert_eq!((mass.attached_kg, mass.unknown), (expected, 0));
        assert_eq!(load::load_of(check.doc(), serde_json::from_value(back.clone()).unwrap()).attached_kg, 0.);
    }
}
