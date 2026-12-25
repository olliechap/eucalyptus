mod support;
use euc_math::Vec3;
use euc_vehicles::*;
use support::{Drive, Ground, DT};

fn state(d: &Drive) -> (f32, f32, f32, f32, Vec3) {
    let c = d.chassis();
    let t = c.rotation;
    let (up, ahead) = (t.rotate(Vec3::Y), t.rotate(-Vec3::Z));
    let flat = Vec3::new(ahead.x, 0.0, ahead.z).normalize_or_zero();
    let side = Vec3::new(-flat.z, 0.0, flat.x);
    (up.dot(side).atan2(up.y).to_degrees(), ahead.y.asin().to_degrees(), c.linear.dot(flat), -c.angular.y, c.linear)
}

fn show(d: &Drive, tick: usize) {
    let (lean, nose, v, yaw, _) = state(d);
    let w = d.wheels();
    println!("{:.2}s lean {lean:6.1} nose {nose:5.1} v {v:5.1} yaw {:5.2} a {:5.2}g steer {:5.1} loads {:5.0} {:5.0}", (tick + 1) as f32 * DT, yaw, yaw * v / 9.81,
        w.states()[0].steer_rad.to_degrees(), w.states()[0].load_n, w.states()[1].load_n);
}

#[test]
fn probe() {
    let desc = examples::motorbike().unwrap();
    let up = GearRequest::Up;
    let hard = VehicleInput { steer: 1.0, throttle: 0.15, ..Default::default() };
    let run = |name: &str, ground, fidelity, speed: f32, gear: usize, input: VehicleInput, kick: f32| {
        let mut d = Drive::new(&desc, ground, speed);
        d.world.get_mut::<Vehicle>(d.vehicle).unwrap().fidelity = fidelity;
        for t in 0..60 { d.step(VehicleInput { gear_request: if t % 10 == 0 && t / 10 < gear { up } else { GearRequest::None }, ..Default::default() }); }
        println!("== {name}");
        for tick in 0..240 {
            if tick == 0 && kick != 0.0 {
                let body = d.world.resource::<euc_physics::PhysicsWorld>().unwrap().body_of(d.vehicle).unwrap();
                let at = d.chassis().position.offset(Vec3::Y * 0.4);
                d.world.resource_mut::<euc_physics::PhysicsWorld>().unwrap().apply_impulse(body, Vec3::X * kick, at).unwrap();
            }
            d.step(input);
            if [2, 5, 11, 23, 35, 59, 119, 179, 239].contains(&tick) { show(&d, tick); }
        }
    };
    use Fidelity::*;
    run("hard 15", Ground::Slabs, Full, 15.0, 3, hard, 0.0);
    run("hard 30", Ground::Slabs, Full, 30.0, 5, VehicleInput { throttle: 0.4, ..hard }, 0.0);
    run("hard 30 reduced", Ground::Slabs, Reduced, 30.0, 5, VehicleInput { throttle: 0.4, ..hard }, 0.0);
    run("hard 15 rolling", Ground::Rolling, Full, 15.0, 3, hard, 0.0);
    run("hard 15 ice", Ground::Ice, Full, 15.0, 3, hard, 0.0);
    run("5", Ground::Slabs, Full, 5.0, 1, hard, 0.0);
    run("launch", Ground::Slabs, Full, 0.0, 1, VehicleInput { throttle: 1.0, ..Default::default() }, 0.0);
    run("brake 25", Ground::Slabs, Full, 25.0, 4, VehicleInput { brake: 1.0, ..Default::default() }, 0.0);
    run("brake in a turn", Ground::Slabs, Full, 20.0, 4, VehicleInput { brake: 0.4, steer: 0.5, ..Default::default() }, 0.0);
    run("kick 200", Ground::Slabs, Full, 15.0, 3, VehicleInput::default(), 200.0);
    run("kick 800", Ground::Slabs, Full, 15.0, 3, VehicleInput::default(), 800.0);
    run("kick standing 200", Ground::Slabs, Full, 0.0, 0, VehicleInput::default(), 200.0);
}
