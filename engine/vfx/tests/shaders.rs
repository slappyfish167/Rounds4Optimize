//! Parse + validate every VFX WGSL module with naga (no GPU needed).

use ss_vfx::gpu::src;

fn validate(name: &str, body: &str) {
    let full = format!("{}{}", src::COMMON, body);
    let module = naga::front::wgsl::parse_str(&full).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&full)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
}

#[test]
fn particle_sim_shader_is_valid() {
    validate("particles_sim", src::SIM);
}

#[test]
fn particle_draw_shader_is_valid() {
    validate("particles_draw", src::DRAW);
}

#[test]
fn decal_shader_is_valid() {
    validate("decal", src::DECAL);
}

#[test]
fn light_shader_is_valid() {
    validate("light", src::LIGHT);
}

#[test]
fn shock_shader_is_valid() {
    validate("shock", src::SHOCK);
}

#[test]
fn particle_sim_has_expected_entry_points() {
    let full = format!("{}{}", src::COMMON, src::SIM);
    let m = naga::front::wgsl::parse_str(&full).unwrap();
    let names: Vec<_> = m.entry_points.iter().map(|e| e.name.as_str()).collect();
    for n in ["init_free", "update", "emit", "finalize"] {
        assert!(names.contains(&n), "missing compute entry {n}");
    }
}
