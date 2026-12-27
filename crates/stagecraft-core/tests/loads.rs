use serde_json::{Value, json};
use stagecraft_core::{Engine, Id, load};

fn run(e: &mut Engine, name: &str, args: Value) -> Value {
    e.execute(name, args).unwrap_or_else(|error| panic!("{name}: {error}"))
}
fn id(value: &Value) -> Id {
    serde_json::from_value(value.clone()).unwrap()
}

#[test]
fn station_and_missing_weights_survive_rehang_and_undo() {
    let mut e = Engine::new();
    let rail = run(&mut e, "truss.create", json!({"start":[0,0,5000],"end":[0,3000,5000]}))["id"].clone();
    let array =
        run(&mut e, "array.create", json!({"parent":rail,"along":1200,"count":3,"cabinet_kg":12}))["id"].clone();
    let report = run(&mut e, "load.report", json!({"ids":[rail]}));
    let row = &report["trusses"][0];
    assert_eq!(row["unknown_weights"], 1);
    assert_eq!(row["attached_kg"], 36.);
    assert_eq!(row["positions"][0]["along_mm"], 1200.);
    assert_eq!(row["positions"][0]["position"][1], 1200.);
    assert_eq!(report["suspended_unknown"], 1);
    run(&mut e, "array.update", json!({"id":array,"hardware_kg":4}));
    let before = load::load_of(e.doc(), id(&rail));
    assert_eq!(before.unknown, 0);
    assert_eq!(before.attached_kg, 40.);
    let sub = run(&mut e, "prop.create", json!({"preset":"sub"}))["id"].clone();
    let pole = run(&mut e, "prop.create", json!({"preset":"pole","parent":sub}))["id"].clone();
    assert_eq!(load::load_of(e.doc(), id(&sub)).unknown, 2);
    run(&mut e, "load.set_weight", json!({"ids":[sub],"weight_kg":50}));
    run(&mut e, "load.set_weight", json!({"ids":[pole],"weight_kg":3}));
    run(&mut e, "array.rehang", json!({"id":array,"parent":pole}));
    assert_eq!(load::load_of(e.doc(), id(&rail)).attached_kg, 0.);
    let stack = load::load_of(e.doc(), id(&sub));
    assert_eq!((stack.total_kg(), stack.unknown), (89., 1));
    let report = run(&mut e, "load.report", json!({}));
    assert_eq!(report["arrays"][0]["total_kg"], 36.);
    assert_eq!(report["arrays"][0]["source"], "array");
    assert_eq!(report["arrays"][0]["unknown_weights"], 1);
    let supported = report["supports"].as_array().unwrap().iter().find(|row| row["id"] == sub).unwrap();
    assert_eq!(supported["total_kg"], 89.);
    assert_eq!(supported["unknown_weights"], 1);
    assert_eq!(report["suspended_unknown"], 0);
    run(&mut e, "history.undo", json!({}));
    assert_eq!(load::load_of(e.doc(), id(&rail)), before);
    assert!(e.execute("load.set_weight", json!({"ids":[pole],"weight_kg":-1})).is_err());
    run(&mut e, "load.set_weight", json!({"ids":[pole]}));
    let stack = load::load_of(e.doc(), id(&sub));
    assert_eq!((stack.total_kg(), stack.unknown), (50., 1));
}

fn hoist(e: &mut Engine, at: [f64; 3], args: Value) -> Value {
    let mut a = json!({ "position": at, "capacity_kg": 250, "weight_kg": 30 });
    a.as_object_mut().unwrap().extend(args.as_object().unwrap().clone());
    run(e, "hoist.create", a)["id"].clone()
}
fn row<'a>(report: &'a Value, id: &Value) -> &'a Value {
    report["hoists"].as_array().unwrap().iter().find(|r| r["id"] == *id).unwrap()
}

#[test]
fn hoists_share_the_truss_below_their_hooks() {
    let mut e = Engine::new();
    // 9 m of F34 at 5 kg/m, one fixture far left.
    let truss =
        run(&mut e, "truss.create", json!({"start":[0,0,6700],"end":[9000,0,6700],"profile":"F34"}))["id"].clone();
    run(&mut e, "fixture.create", json!({"parent":truss,"position":[0,0,-145],"weight_kg":40}));
    let left = hoist(&mut e, [1000., 0., 6845.], json!({}));
    let right = hoist(&mut e, [9000., 0., 6845.], json!({}));
    // Not over this truss.
    let other = hoist(&mut e, [5000., 1000., 6845.], json!({}));
    let rep = run(&mut e, "load.report", json!({}));
    // 45 kg at 4.5 m and 40 kg at 0 m on hooks at 1 m and 9 m.
    let want = (45. * 4.5 + 40. * 9.) / 8.;
    let l = row(&rep, &left);
    assert!((l["attached_kg"].as_f64().unwrap() - want).abs() < 0.06, "{l}");
    assert!((l["utilisation_pct"].as_f64().unwrap() - want / 2.5).abs() < 0.06);
    let r = row(&rep, &right)["attached_kg"].as_f64().unwrap();
    assert!((r - (85. - want)).abs() < 0.06, "{r}");
    assert_eq!(row(&rep, &other)["attached_kg"], 0.);
    assert_eq!(rep["lifts"][0]["method"], "lever");
    assert_eq!(rep["lifts"][0]["shares"].as_array().unwrap().len(), 2);
    assert_eq!(rep["suspended_kg"], 85. + 90.);
    // Other places say the same.
    let got = run(&mut e, "object.get", json!({"id":left}))["load"]["attached_kg"].as_f64().unwrap();
    assert!((got - want).abs() < 1e-6);
    // Lifted off the hooks nothing is shared.
    run(&mut e, "object.move", json!({"ids":[truss],"delta":[0,0,-2000]}));
    let rep = run(&mut e, "load.report", json!({}));
    assert_eq!((rep["lifts"].as_array().unwrap().len(), &row(&rep, &left)["attached_kg"]), (0, &json!(0.)));
}

#[test]
fn a_truss_attached_to_one_hoist_still_shares_with_the_others() {
    let mut e = Engine::new();
    let a = hoist(&mut e, [0., 0., 6845.], json!({}));
    let truss = run(&mut e, "truss.create", json!({"parent":a,"start":[0,0,-145],"end":[8000,0,-145],"profile":"F34"}))
        ["id"]
        .clone();
    let rep = run(&mut e, "load.report", json!({}));
    assert_eq!((&row(&rep, &a)["attached_kg"], &rep["lifts"][0]["status"]), (&json!(40.), &json!("tips")));
    let b = hoist(&mut e, [8000., 0., 6845.], json!({}));
    let c = hoist(&mut e, [4000., 0., 6845.], json!({"capacity_kg": 20}));
    let rep = run(&mut e, "load.report", json!({"ids":[a, b, c]}));
    assert_eq!(rep["lifts"][0]["body"], truss);
    assert_eq!(rep["lifts"][0]["method"], "continuous");
    let kg = |id| row(&rep, id)["attached_kg"].as_f64().unwrap();
    assert_eq!([kg(&a), kg(&b), kg(&c)], [7.5, 7.5, 25.]);
    assert_eq!((row(&rep, &a)["over"].as_bool(), row(&rep, &c)["over"].as_bool()), (Some(false), Some(true)));
    let rep = run(&mut e, "load.report", json!({}));
    assert_eq!(rep["suspended_kg"], 40. + 90.);
}

#[test]
fn runs_on_hoists() {
    let mut e = Engine::new();
    // A closed square hangs level on four corners.
    let run_id = run(
        &mut e,
        "truss.run",
        json!({"points":[[0,0,6000],[4000,0,6000],[4000,4000,6000],[0,4000,6000]],"closed":true,"profile":"F34"}),
    )["id"]
        .clone();
    let all: Vec<Value> = [[0., 0.], [4000., 0.], [4000., 4000.], [0., 4000.]]
        .iter()
        .map(|p| hoist(&mut e, [p[0], p[1], 6145.], json!({})))
        .collect();
    let rep = run(&mut e, "load.report", json!({}));
    let lift = &rep["lifts"][0];
    assert_eq!((&lift["body"], &lift["method"], &lift["status"]), (&run_id, &json!("rigid"), &json!("ok")), "{lift}");
    let total = lift["total_kg"].as_f64().unwrap();
    for h in &all {
        assert!((row(&rep, h)["attached_kg"].as_f64().unwrap() - total / 4.).abs() < 0.1, "{lift}");
    }
    // A missing weight stays visible at every hoist.
    run(&mut e, "fixture.create", json!({"parent":run_id,"position":[2000,0,0]}));
    let rep = run(&mut e, "load.report", json!({}));
    assert_eq!(row(&rep, &all[0])["unknown_weights"], 1);
}

#[test]
fn a_sling_goes_around_the_beams_above_the_hoist() {
    let mut e = Engine::new();
    let mut beam = |y: f64| {
        run(&mut e, "beam.create", json!({"start":[-3000,y,4000],"end":[3000,y,4000],"width":140,"height":400}))["id"]
            .clone()
    };
    let pair = [beam(-240.), beam(240.)];
    let far = beam(2000.);
    let h = hoist(&mut e, [500., 100., 3000.], json!({}));
    let r = run(&mut e, "hoist.sling", json!({"ids":[h]}));
    let s = &r["hoists"][0];
    let mut found: Vec<_> = s["beams"].as_array().unwrap().clone();
    found.sort_by_key(ToString::to_string);
    let mut want = pair.to_vec();
    want.sort_by_key(ToString::to_string);
    assert_eq!(found, want, "both of the pair, not {far}");
    // Underside 3800, the pair is 620 wide and stands 100 off the hoist's middle.
    assert_eq!(s["sling"]["hook"], 250.0, "close below: just over the body");
    assert_eq!(s["sling"]["around"][0], json!([0.0, -410.0, 800.0]));
    assert_eq!(s["sling"]["around"][2], json!([0.0, 210.0, 1200.0]));
    let r = run(&mut e, "hoist.sling", json!({"ids":[h],"beams":[pair[1]],"drop":300,"color":"#b8a878"}));
    assert_eq!(r["hoists"][0]["sling"]["hook"], 500.0);
    assert!(e.execute("hoist.sling", json!({"ids":[h],"beams":[h]})).is_err());
    let lone = hoist(&mut e, [500., 9000., 3000.], json!({}));
    assert!(e.execute("hoist.sling", json!({"ids":[lone]})).is_err(), "nothing above");
    assert!(run(&mut e, "hoist.sling", json!({"ids":[h],"remove":true}))["hoists"][0]["sling"].is_null());
}
