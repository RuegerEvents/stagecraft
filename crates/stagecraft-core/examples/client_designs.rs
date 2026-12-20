//! Generate a self-contained client meeting project from the bundled demo profile.
use serde_json::{Value, json};
use stagecraft_core::Engine;
use std::path::PathBuf;

fn main() {
    let path = PathBuf::from(std::env::args_os().nth(1).expect("supply a new .stagecraft path"));
    assert!(!path.exists(), "refusing to overwrite an existing project");
    let mut engine = Engine::new();
    let mut run = |cmd: &str, args: Value| engine.execute(cmd, args).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    let profile = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/gdtf/StageCraft Demo@Spot 300.gdtf");
    run("gdtf.import", json!({"path":profile}));
    run("doc.set_meta", json!({"project":"Client meeting · Lighting and PA"}));
    for x in [-2000, 0, 2000] {
        for y in [500, 1500, 2500] {
            run("platform.create", json!({"position":[x,y,0],"height":400}));
        }
    }
    for x in [-2400, 2400] {
        let plant = run("prop.create", json!({"preset":"plant_m","position":[x,2200,0]}))["id"].clone();
        run("object.set_attrs", json!({"ids":[plant],"attrs":{"source":"venue"}}));
    }
    run("prop.create", json!({"preset":"lectern","position":[0,850,0]}));
    let mut rig = Vec::new();
    for x in [-3400, 3400] {
        rig.push(run("truss.create", json!({"start":[x,1800,0],"end":[x,1800,3800]}))["id"].clone());
    }
    let bar = run("truss.create", json!({"start":[-3550,1800,3950],"end":[3550,1800,3950]}))["id"].clone();
    rig.push(bar.clone());
    let mut lamps = Vec::new();
    for (i, x) in [900, 2600, 4500, 6200].into_iter().enumerate() {
        lamps.push(run("fixture.create",json!({"parent":bar,"position":[x,0,-160],"gdtf":"StageCraft Demo@Spot 300","fid":101+i,"address":1+32*i}))["id"].clone());
    }
    run("variant.create", json!({"group":"Lighting","ids":rig,"original":"Portal","name":"Stands"}));
    for (i, x) in [-3680, 3680].into_iter().enumerate() {
        let stand = run("prop.create", json!({"preset":"tbar","position":[x,1600,0]}))["id"].clone();
        run("variant.assign", json!({"group":"Lighting","ids":[stand]}));
        let light = &lamps[i * 3];
        run("object.attach", json!({"parent":stand,"ids":[light]}));
        run("object.set_placement", json!({"id":light,"position":[0,0,2570]}));
    }
    run("object.delete", json!({"ids":rig,"children":"delete","reserve_patch":true}));
    let mut stands = Vec::new();
    for x in [-3900, 3900] {
        let stand = run("prop.create", json!({"preset":"tripod","position":[x,-500,0]}))["id"].clone();
        let top = run("prop.create", json!({"preset":"top12","parent":stand}))["id"].clone();
        run("object.set_attrs", json!({"ids":[stand,top],"attrs":{"source":"rental"}}));
        stands.push(stand);
    }
    run("assembly.save", json!({"name":"12 inch top on tripod","ids":[stands[0]]}));
    run("variant.create", json!({"group":"PA","ids":stands,"original":"Tops","name":"With subs"}));
    for x in [-2450, 2450] {
        let sub = run("prop.create", json!({"preset":"sub","position":[x,-430,0]}))["id"].clone();
        run("object.set_attrs", json!({"ids":[sub],"attrs":{"source":"rental"}}));
        run("variant.assign", json!({"group":"PA","ids":[sub]}));
    }
    for (name, lighting, pa) in
        [("Compact", "Stands", "Tops"), ("Client choice", "Portal", "Tops"), ("Full", "Portal", "With subs")]
    {
        run("variant.switch", json!({"group":"Lighting","name":lighting}));
        run("variant.switch", json!({"group":"PA","name":pa}));
        run("variant.save", json!({"name":name}));
        let sheet = run("sheet.create", json!({"name":name,"paper":"a3","orientation":"landscape","combination":name}))
            ["id"]
            .clone();
        for (view, y) in [("plan", 205), ("front", 90)] {
            run("viewport.create", json!({"sheet":sheet,"view":view,"scale":50,"position":[160,y]}));
        }
    }
    run("doc.save", json!({"path":path}));
    let mut check = Engine::new();
    check.execute("doc.open", json!({"path":path})).unwrap();
    for (name, count) in [("Compact", 2), ("Full", 4), ("Client choice", 2)] {
        check.execute("variant.apply", json!({"name":name})).unwrap();
        assert_eq!(
            check
                .doc()
                .objects
                .values()
                .filter(|o| matches!(o.kind, stagecraft_core::ObjectKind::Fixture { .. }))
                .count(),
            if name == "Compact" { 2 } else { 4 }
        );
        let rental = check.execute("materials.list", json!({"source":"rental"})).unwrap();
        assert_eq!(
            rental["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["category"] == "Audio")
                .map(|r| r["quantity"].as_u64().unwrap())
                .sum::<u64>(),
            count
        );
    }
}
