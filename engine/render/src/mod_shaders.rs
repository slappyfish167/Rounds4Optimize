//! Mod bullet shaders ("styles"): sandboxed, validated WGSL snippets compiled
//! into the single projectile shader (one pipeline, one draw, any number of styles).
//!
//! A snippet is one function with this exact signature:
//!
//! ```wgsl
//! fn style(uv: vec2<f32>, color: vec3<f32>, glow: f32, t: f32, seed: f32) -> vec3<f32> {
//!     // uv: bullet-local, in radii, x along the flight direction
//!     // color: owner colour (linear), glow: card glow, t: seconds, seed: per-bullet 0..1
//!     // return additive HDR colour
//! }
//! ```
//!
//! Rules (checked before anything reaches the GPU): exactly one function, no
//! attributes/bindings/globals, no loops (an unbounded GPU loop can hang the
//! device), no `discard`, at most 4 KB. It may read `G` (time, screen) and `P`
//! (palette) and call the shared helpers (`hash21`, `value_noise`, `rot2`).
//! Invalid snippets are rejected with a message; bullets using them keep the
//! default look.

pub const COMMON: &str = include_str!("shaders/common.wgsl");
pub const DEFAULT_STYLES: &str = include_str!("shaders/styles_default.wgsl");
pub const SCENE: &str = include_str!("shaders/scene.wgsl");
pub const MAX_STYLES: usize = 63;
const MAX_BYTES: usize = 4096;

pub struct StyleSet {
    /// WGSL defining `style_1..N` and `dispatch_style`.
    pub code: String,
    /// `name_hash` of each accepted style; slot = index + 1.
    pub hashes: Vec<u32>,
    pub errors: Vec<String>,
}

fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '/' && it.peek() == Some(&'/') {
            for c2 in it.by_ref() {
                if c2 == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else if c == '/' && it.peek() == Some(&'*') {
            it.next();
            let mut prev = ' ';
            for c2 in it.by_ref() {
                if prev == '*' && c2 == '/' {
                    break;
                }
                prev = c2;
            }
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

/// Sandbox rules on the source text.
pub fn sandbox_check(body: &str) -> Result<String, String> {
    if body.len() > MAX_BYTES {
        return Err(format!("snippet is {} bytes (max {MAX_BYTES})", body.len()));
    }
    let s = strip_comments(body);
    let t = s.trim();
    if !t.starts_with("fn style(") {
        return Err("must contain exactly one function, starting with `fn style(` (nothing else at module scope)".into());
    }
    if !t.ends_with('}') {
        return Err("must end with the closing `}` of `style`".into());
    }
    // Braces: the first `{` must close exactly at the end.
    let open = t.find('{').ok_or("missing function body")?;
    let mut depth = 0i32;
    for (i, ch) in t.char_indices().skip(open) {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 && i != t.len() - 1 {
                    return Err("only one function is allowed".into());
                }
            }
            _ => {}
        }
    }
    if t.contains('@') {
        return Err("attributes (`@...`) are not allowed".into());
    }
    let banned =
        ["loop", "while", "for", "discard", "fn", "var", "override", "const_assert", "textureLoad", "textureSample", "textureStore"];
    let mut fn_count = 0;
    for tok in t.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        if tok == "fn" {
            fn_count += 1;
            continue;
        }
        if banned.contains(&tok) {
            return Err(format!("`{tok}` is not allowed in bullet styles (no loops, discard, globals or textures)"));
        }
    }
    if fn_count != 1 {
        return Err("exactly one `fn` is allowed".into());
    }
    Ok(t.to_string())
}

/// Parse + validate a full WGSL module with naga.
pub fn naga_check(src: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(src).map_err(|e| e.emit_to_string(src))?;
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .map(|_| ())
        .map_err(|e| format!("{e:?}"))
}

fn dispatch(n: usize) -> String {
    let mut d = String::from(
        "fn dispatch_style(s: u32, uv: vec2<f32>, color: vec3<f32>, glow: f32, t: f32, seed: f32) -> vec3<f32> {\n    switch s {\n",
    );
    for k in 1..=n {
        d.push_str(&format!("        case {k}u: {{ return style_{k}(uv, color, glow, t, seed); }}\n"));
    }
    d.push_str("        default: { return color; }\n    }\n}\n");
    d
}

/// Validate each `(name, body)` snippet and compose the accepted ones.
pub fn build_styles(snippets: &[(String, String)]) -> StyleSet {
    let mut code = String::new();
    let mut hashes = Vec::new();
    let mut errors = Vec::new();
    for (name, body) in snippets {
        if hashes.len() >= MAX_STYLES {
            errors.push(format!("{name}: too many bullet styles (max {MAX_STYLES})"));
            continue;
        }
        let checked = match sandbox_check(body) {
            Ok(t) => t,
            Err(e) => {
                errors.push(format!("{name}: rejected: {e}"));
                continue;
            }
        };
        let k = hashes.len() + 1;
        let renamed = checked.replacen("fn style(", &format!("fn style_{k}("), 1);
        // Signature check: calling it with the contract's argument types must type-check.
        let probe = format!(
            "{COMMON}\n{renamed}\nfn probe_{k}() -> vec3<f32> {{ return style_{k}(vec2<f32>(0.0), vec3<f32>(1.0), 1.0, 0.0, 0.5); }}\n"
        );
        if let Err(e) = naga_check(&probe) {
            errors.push(format!("{name}: rejected by WGSL validation: {e}"));
            continue;
        }
        code.push_str(&renamed);
        code.push('\n');
        hashes.push(ss_mod_api::name_hash(name));
    }
    code.push_str(&dispatch(hashes.len()));
    StyleSet { code, hashes, errors }
}

/// The full scene shader source with the given style code.
pub fn scene_source(style_code: &str) -> String {
    format!("{COMMON}\n{style_code}\n{SCENE}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "// plasma\nfn style(uv: vec2<f32>, color: vec3<f32>, glow: f32, t: f32, seed: f32) -> vec3<f32> {\n    let d = length(uv);\n    return color * exp(-d * d) * glow * (1.0 + 0.5 * sin(t * 10.0 + seed));\n}\n";

    #[test]
    fn accepts_a_good_style_and_builds_a_valid_scene_shader() {
        let set = build_styles(&[("m:plasma".into(), GOOD.into())]);
        assert!(set.errors.is_empty(), "{:?}", set.errors);
        assert_eq!(set.hashes, vec![ss_mod_api::name_hash("m:plasma")]);
        naga_check(&scene_source(&set.code)).expect("composed scene shader validates");
    }

    #[test]
    fn rejects_unsafe_or_broken_snippets() {
        let cases = [
            ("loop", "fn style(uv: vec2<f32>, color: vec3<f32>, glow: f32, t: f32, seed: f32) -> vec3<f32> { loop { } return color; }"),
            (
                "binding",
                "@group(0) @binding(9) var<uniform> x: vec4<f32>;\nfn style(uv: vec2<f32>, color: vec3<f32>, glow: f32, t: f32, seed: f32) -> vec3<f32> { return color; }",
            ),
            (
                "two fns",
                "fn style(uv: vec2<f32>, color: vec3<f32>, glow: f32, t: f32, seed: f32) -> vec3<f32> { return color; }\nfn evil() {}",
            ),
            ("signature", "fn style(uv: vec2<f32>) -> vec3<f32> { return vec3<f32>(uv, 0.0); }"),
            ("syntax", "fn style(uv: vec2<f32>, color: vec3<f32>, glow: f32, t: f32, seed: f32) -> vec3<f32> { return color +; }"),
            ("discard", "fn style(uv: vec2<f32>, color: vec3<f32>, glow: f32, t: f32, seed: f32) -> vec3<f32> { discard; }"),
        ];
        for (what, src) in cases {
            let set = build_styles(&[("m:bad".into(), src.into())]);
            assert!(set.hashes.is_empty(), "{what} should be rejected");
            assert_eq!(set.errors.len(), 1, "{what}");
        }
        // Bad snippets never break the default shader.
        naga_check(&scene_source(&build_styles(&[]).code)).unwrap();
    }
}
