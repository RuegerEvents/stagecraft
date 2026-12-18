//! A small touring rig built from our own profiles and GLB geometry.
//! Exercises the same archive reader, transforms and mixed modes as a user file.
use glam::{Mat4, Vec3};
use stagecraft_gdtf::{Mesh, PrimitiveType, models::primitives::primitive};
use stagecraft_mvr::{self as mvr, DmxAddress, Geometry, Layer, Matrix, Mvr, Object, ObjectKind, Uuid};

const HEAD: &str = "BeamCraft@Spectrum.gdtf";
const BAR: &str = "StageCraft Demo@Pixel Bar 8.gdtf";

fn truss() -> Mesh {
    let mut mesh = Mesh::default();
    let mut pipe = |a: Vec3, b: Vec3, d: f32| {
        let tube = primitive(&PrimitiveType::Cylinder, Vec3::new(d, d, a.distance(b)));
        let transform =
            Mat4::from_rotation_translation(glam::Quat::from_rotation_arc(Vec3::Z, (b - a).normalize()), (a + b) * 0.5);
        mesh.append(&tube, transform, "Tube");
    };
    for y in [-150., 150.] {
        for z in [0., 300.] {
            pipe(Vec3::new(-4600., y, z), Vec3::new(4600., y, z), 50.);
        }
        for i in 0..24 {
            let x = -4600. + i as f32 * 9200. / 24.;
            let z = if i % 2 == 0 { 0. } else { 300. };
            pipe(Vec3::new(x, y, z), Vec3::new(x + 9200. / 24., y, 300. - z), 20.);
            pipe(Vec3::new(x, y, z), Vec3::new(x, -y, z), 20.);
        }
    }
    mesh
}

pub fn scene() -> mvr::Import {
    build(false)
}

pub fn build(optics: bool) -> mvr::Import {
    let mut file = Mvr::default();
    let mut layer = Layer::new(Uuid::from_u128(1), "Main stage");
    file.resources.insert(HEAD, include_bytes!("../../../testdata/gdtf/BeamCraft@Spectrum.gdtf").to_vec());
    file.resources.insert(BAR, include_bytes!("../../../testdata/gdtf/StageCraft Demo@Pixel Bar 8.gdtf").to_vec());
    let mut model = |id, name: &str, kind, mesh: Mesh, at: Matrix| {
        let mut obj = Object::new(kind, Uuid::from_u128(id), name);
        obj.matrix = at;
        let file_name = format!("{name}.glb");
        file.resources.insert(&file_name, mvr::glb::write_glb(&mesh.positions, &mesh.normals, &mesh.indices));
        obj.geometries.push(Geometry::Geometry3D { file_name, matrix: Matrix::IDENTITY });
        layer.children.push(obj);
    };
    model(
        2,
        "Deck",
        ObjectKind::SceneObject,
        primitive(&PrimitiveType::Cube, Vec3::new(10200., 6200., 450.)),
        Matrix::translation(0., 0., 225.),
    );
    model(3, "Back truss", ObjectKind::Truss, truss(), Matrix::translation(0., 1600., 5300.));
    for i in 0..8 {
        let bar = i >= 6;
        let mut o =
            Object::new(ObjectKind::Fixture, Uuid::from_u128(101 + i), if bar { "Pixel Bar 8" } else { "Spectrum" });
        o.fixture_id = (101 + i).to_string();
        o.gdtf_spec = Some(if bar { BAR } else { HEAD }.into());
        o.gdtf_mode = Some(
            if bar {
                "Split"
            } else if optics {
                "Optics"
            } else {
                "Standard"
            }
            .into(),
        );
        o.matrix = Matrix::translation(
            if bar { (i as f64 - 6.5) * 3040. } else { (i as f64 - 2.5) * 1520. },
            if bar { 1480. } else { 1600. },
            5275.,
        );
        o.addresses.push(DmxAddress::new(0, 1, 1 + (if optics { 24 } else { 20 }) * i as u32));
        if bar {
            o.addresses.push(DmxAddress::new(1, 2, 1 + 24 * (i as u32 - 6)));
        }
        layer.children.push(o);
    }
    file.scene.layers.push(layer);
    mvr::read_mvr(&mvr::write_mvr(&file).expect("demo export")).expect("demo archive")
}

pub fn light(rig: &mut super::Session) {
    for (i, u) in rig.units.iter_mut().enumerate() {
        let d = u.device.as_mut().expect("demo profile");
        if i < 6 {
            let rgb = if i % 2 == 0 { [255, 92, 18] } else { [14, 96, 255] };
            for (ch, value) in rgb.into_iter().enumerate() {
                d.set(4 + ch, value).unwrap();
            }
            let pan = if i % 2 == 0 { 29. } else { -29. };
            d.set(0, ((pan + 270.) * 65535. / 540.) as u32).unwrap();
            d.set(1, ((135. - 32.) * 65535. / 270.) as u32).unwrap();
            d.set(11, 27).unwrap();
            if i == 2 || i == 3 {
                d.set(15, 200).unwrap();
            }
        } else {
            d.frame[0] = vec![45, 255];
            for px in d.frame[1].as_chunks_mut::<3>().0 {
                px.copy_from_slice(&[80, 32, 220]);
            }
        }
    }
}
