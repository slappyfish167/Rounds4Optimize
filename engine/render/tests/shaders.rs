//! Parse + validate every WGSL module at test time (no GPU needed).

fn validate(name: &str, src: &str) {
    let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(src)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
}

#[test]
fn scene_shader_is_valid() {
    validate(
        "scene",
        concat!(
            include_str!("../src/shaders/common.wgsl"),
            include_str!("../src/shaders/styles_default.wgsl"),
            include_str!("../src/shaders/scene.wgsl")
        ),
    );
}

#[test]
fn post_shader_is_valid() {
    validate("post", concat!(include_str!("../src/shaders/common.wgsl"), include_str!("../src/shaders/post.wgsl")));
}

#[test]
fn extras_shader_is_valid() {
    validate("extras", concat!(include_str!("../src/shaders/common.wgsl"), include_str!("../src/shaders/extras.wgsl")));
}
