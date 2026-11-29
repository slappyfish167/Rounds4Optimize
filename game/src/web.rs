//! Browser glue (wasm32 only): settings in localStorage, options from the page URL, the canvas, the
//! loading / error overlay in `index.html`, and touch detection.

use wasm_bindgen::JsCast;
use web_sys::{HtmlCanvasElement, window};

const PREFIX: &str = "stackshot/";

/// Panic messages go to the browser console (with a stack) instead of vanishing.
pub fn init() {
    console_error_panic_hook::set_once();
}

pub fn storage_get(name: &str) -> Option<String> {
    window()?.local_storage().ok()??.get_item(&format!("{PREFIX}{name}")).ok()?
}

pub fn storage_set(name: &str, text: &str) -> Result<(), String> {
    let s = window().and_then(|w| w.local_storage().ok().flatten()).ok_or("localStorage is not available")?;
    s.set_item(&format!("{PREFIX}{name}"), text).map_err(|e| format!("{e:?}"))
}

/// Command-line style options from the page URL: `?play&players=4&quality=low` is
/// `--play --players 4 --quality low`. Online and file options don't exist on the web.
pub fn args() -> Vec<String> {
    let search = window().and_then(|w| w.location().search().ok()).unwrap_or_default();
    let mut out = Vec::new();
    for pair in search.trim_start_matches('?').split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let dec = |s: &str| js_sys::decode_uri_component(s).ok().and_then(|v| v.as_string()).unwrap_or_else(|| s.to_string());
        out.push(format!("--{}", dec(k)));
        if !v.is_empty() {
            out.push(dec(v));
        }
    }
    out
}

/// A touchscreen is the primary pointer (phones, tablets).
pub fn is_touch_device() -> bool {
    let Some(w) = window() else { return false };
    let coarse = w.match_media("(pointer: coarse)").ok().flatten().is_some_and(|m| m.matches());
    coarse || w.navigator().max_touch_points() > 0 && !w.match_media("(any-pointer: fine)").ok().flatten().is_some_and(|m| m.matches())
}

/// The page's `<canvas id="game">`.
pub fn canvas() -> Option<HtmlCanvasElement> {
    window()?.document()?.get_element_by_id("game")?.dyn_into().ok()
}

fn overlay_text(id: &str, text: &str) {
    if let Some(el) = window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id(id)) {
        el.set_text_content(Some(text));
    }
}

/// Show a fatal error in the page (WebGPU missing, device lost, ...).
pub fn fail(msg: &str) {
    web_sys::console::error_1(&msg.into());
    overlay_text("error", msg);
    if let Some(el) = window().and_then(|w| w.document()).and_then(|d| d.body()) {
        let _ = el.class_list().add_1("failed");
    }
}

/// The game is up: hide the loading overlay.
pub fn ready() {
    if let Some(el) = window().and_then(|w| w.document()).and_then(|d| d.body()) {
        let _ = el.class_list().add_1("ready");
    }
}

/// `println!` goes nowhere in a browser: log to the developer console instead.
pub fn log(msg: &str) {
    web_sys::console::log_1(&msg.into());
}

pub fn warn(msg: &str) {
    web_sys::console::warn_1(&msg.into());
}

/// The wasm heap's current size in MiB (it only ever grows).
pub fn heap_mib() -> usize {
    core::arch::wasm32::memory_size(0) * 64 / 1024
}
