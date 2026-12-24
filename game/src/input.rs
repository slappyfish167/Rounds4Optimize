//! Input devices: keyboard + mouse and gamepads (gilrs), mapped to the sim's
//! `PlayerInput` for gameplay and to [`Action`]s for menus.
//!
//! Gamepads use the standard layout (gilrs names, Xbox labels in brackets):
//!
//! | | |
//! |---|---|
//! | move | left stick / d-pad |
//! | aim | right stick (the last aim is kept when it's released) |
//! | fire | RT / RB |
//! | parry (tap) / block (hold) | LT / B |
//! | jump | A / LB |
//! | ability | X / Y |
//! | pause | Start |
//!
//! On a Steam Deck with Steam Input's gamepad template the built-in controls
//! show up as such a standard pad, so no keyboard/mouse template is needed.
//!
//! Everything here only *produces* inputs; the sim sees `PlayerInput`s, which
//! are recorded and sent over the network like keyboard input.

use std::time::Duration;
use web_time::Instant;

use gilrs::{Axis, Button, EventType, GamepadId, Gilrs};
use glam::Vec2;
use ss_core::dmath;
use ss_render::Renderer;
use ss_sim::{PlayerInput, World, button};
use winit::keyboard::KeyCode;

/// Where a menu action came from (so a pad can claim a player slot).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Keyboard,
    Mouse,
    Pad(usize),
}

/// Menu navigation, from any device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Confirm,
    Back,
    Pause,
    /// Text fields.
    Backspace,
    /// Select on a pad, C on the keyboard in a match: the sandbox card menu in a
    /// sandbox match; menus treat it as Back.
    Cards,
}

/// Keyboard + mouse held state.
#[derive(Default)]
pub struct Keys {
    pub left: bool,
    pub right: bool,
    pub jump: bool,
    pub fire: bool,
    pub block: bool,
    pub ability: bool,
    pub cursor: Vec2,
}

impl Keys {
    pub fn to_input(&self, world: &World, r: &Renderer, me: usize) -> PlayerInput {
        let p = &world.players[me.min(world.players.len() - 1)];
        let target = r.screen_to_world(world, self.cursor);
        let dir = dmath::normalize_or(target - p.pos, p.aim);
        let mut b = 0;
        if self.jump {
            b |= button::JUMP;
        }
        if self.fire {
            b |= button::FIRE;
        }
        if self.block {
            b |= button::BLOCK;
        }
        if self.ability {
            b |= button::ABILITY;
        }
        PlayerInput { move_x: self.right as i8 - self.left as i8, buttons: b, aim: dmath::dir_to_aim(dir), ..Default::default() }
            .with_cursor(target, world.map.size)
    }

    /// Releasing everything (focus lost, menu opened) so no key sticks.
    pub fn release(&mut self) {
        let c = self.cursor;
        *self = Keys { cursor: c, ..Default::default() };
    }
}

pub struct Pad {
    pub id: usize,
    pub name: String,
    gid: GamepadId,
    /// Last right-stick aim direction (kept when the stick is released).
    aim: Option<Vec2>,
    /// Stick menu edges: -1/0/1 last frame for x and y.
    stick_edge: (i8, i8),
}

/// Live rumble effects (dropping a gilrs effect stops it, so they're kept until done).
struct Rumble {
    effect: gilrs::ff::Effect,
    until: Instant,
}

pub struct Input {
    gilrs: Option<Gilrs>,
    pub pads: Vec<Pad>,
    pub keys: Keys,
    /// On-screen twin sticks and buttons.
    pub touch: crate::touch::Touch,
    actions: Vec<(Source, Action)>,
    /// Text typed this frame (menus with a text field).
    pub typed: String,
    rumbles: Vec<Rumble>,
    pub gilrs_error: Option<String>,
    /// The mouse moved this frame (menus switch to pointer hover).
    pub mouse_moved: bool,
    pub clicked: bool,
    /// Left button held (menus: dragging in the character creator).
    pub mouse_down: bool,
    /// Wheel notches this frame (up = positive).
    pub wheel: f32,
}

const STICK_DEAD: f32 = 0.35;
const AIM_DEAD: f32 = 0.3;

impl Input {
    pub fn new() -> Self {
        let (gilrs, err) = match Gilrs::new() {
            Ok(g) => (Some(g), None),
            Err(gilrs::Error::NotImplemented(g)) => (Some(g), Some("gamepads not supported on this platform".into())),
            Err(e) => (None, Some(format!("gamepads unavailable: {e}"))),
        };
        let mut s = Self {
            gilrs,
            pads: Vec::new(),
            keys: Keys::default(),
            touch: Default::default(),
            actions: Vec::with_capacity(32),
            typed: String::new(),
            rumbles: Vec::new(),
            gilrs_error: err,
            mouse_moved: false,
            clicked: false,
            mouse_down: false,
            wheel: 0.0,
        };
        if let Some(g) = &s.gilrs {
            let found: Vec<(GamepadId, String)> = g.gamepads().map(|(id, gp)| (id, gp.name().to_string())).collect();
            for (gid, name) in found {
                s.add_pad(gid, name);
            }
        }
        s
    }

    fn add_pad(&mut self, gid: GamepadId, name: String) {
        let id: usize = gid.into();
        if !self.pads.iter().any(|p| p.id == id) {
            self.pads.push(Pad { id, name, gid, aim: None, stick_edge: (0, 0) });
        }
    }

    /// Start of a frame: read gamepad events, turn them into menu actions.
    pub fn poll(&mut self) -> Vec<String> {
        let mut notes = Vec::new();
        self.rumbles.retain(|r| r.until > Instant::now());
        let Some(g) = self.gilrs.as_mut() else { return notes };
        let mut events = Vec::new();
        while let Some(ev) = g.next_event() {
            events.push((ev.id, ev.event));
        }
        for (gid, ev) in events {
            let id: usize = gid.into();
            match ev {
                EventType::Connected => {
                    let name = self.gilrs.as_ref().map(|g| g.gamepad(gid).name().to_string()).unwrap_or_default();
                    notes.push(format!("CONTROLLER CONNECTED: {}", name.to_uppercase()));
                    self.add_pad(gid, name);
                }
                EventType::Disconnected => {
                    if let Some(p) = self.pads.iter().position(|p| p.id == id) {
                        notes.push(format!("CONTROLLER DISCONNECTED: {}", self.pads[p].name.to_uppercase()));
                        self.pads.remove(p);
                    }
                }
                EventType::ButtonPressed(b, _) => {
                    let a = match b {
                        Button::South => Some(Action::Confirm),
                        Button::East => Some(Action::Back),
                        Button::Start => Some(Action::Pause),
                        // Back in menus; opens the sandbox card menu in a sandbox match (B blocks there).
                        Button::Select => Some(Action::Cards),
                        // Reset a rules row / delete a saved preset (Backspace on keyboards).
                        Button::West => Some(Action::Backspace),
                        Button::DPadUp => Some(Action::Up),
                        Button::DPadDown => Some(Action::Down),
                        Button::DPadLeft => Some(Action::Left),
                        Button::DPadRight => Some(Action::Right),
                        _ => None,
                    };
                    if let Some(a) = a {
                        self.actions.push((Source::Pad(id), a));
                    }
                }
                _ => {}
            }
        }
        // Left stick as menu d-pad (edge-triggered).
        if let Some(g) = &self.gilrs {
            for p in &mut self.pads {
                let gp = g.gamepad(p.gid);
                let x = gp.value(Axis::LeftStickX);
                let y = gp.value(Axis::LeftStickY);
                let ex = if x > 0.6 {
                    1
                } else if x < -0.6 {
                    -1
                } else {
                    0
                };
                let ey = if y > 0.6 {
                    1
                } else if y < -0.6 {
                    -1
                } else {
                    0
                };
                if ex != p.stick_edge.0 && ex != 0 {
                    self.actions.push((Source::Pad(p.id), if ex > 0 { Action::Right } else { Action::Left }));
                }
                if ey != p.stick_edge.1 && ey != 0 {
                    self.actions.push((Source::Pad(p.id), if ey > 0 { Action::Up } else { Action::Down }));
                }
                p.stick_edge = (ex, ey);
            }
        }
        notes
    }

    /// Keyboard press from the window (menu actions; held state is handled by the caller).
    pub fn key(&mut self, code: KeyCode, down: bool) {
        if !down {
            return;
        }
        let a = match code {
            KeyCode::ArrowUp | KeyCode::KeyW => Action::Up,
            KeyCode::ArrowDown | KeyCode::KeyS => Action::Down,
            KeyCode::ArrowLeft | KeyCode::KeyA => Action::Left,
            KeyCode::ArrowRight | KeyCode::KeyD => Action::Right,
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => Action::Confirm,
            KeyCode::Escape => Action::Back,
            KeyCode::Backspace | KeyCode::Delete => Action::Backspace,
            _ => return,
        };
        self.actions.push((Source::Keyboard, a));
    }

    pub fn push(&mut self, s: Source, a: Action) {
        self.actions.push((s, a));
    }

    /// Take this frame's menu actions.
    pub fn take_actions(&mut self) -> Vec<(Source, Action)> {
        std::mem::take(&mut self.actions)
    }

    pub fn end_frame(&mut self) {
        self.typed.clear();
        self.mouse_moved = false;
        self.clicked = false;
        self.wheel = 0.0;
        self.actions.clear();
    }

    /// Gameplay input from a gamepad. `assist` (0..1) bends aim toward an enemy within ~14 degrees.
    pub fn pad_input(&mut self, pad: usize, world: &World, me: usize, assist: f32) -> PlayerInput {
        let Some(g) = self.gilrs.as_ref() else { return PlayerInput::default() };
        let Some(p) = self.pads.iter_mut().find(|p| p.id == pad) else { return PlayerInput::default() };
        let gp = g.gamepad(p.gid);
        let trig = |b: Button| gp.button_data(b).map_or(0.0, |d| d.value()).max(gp.is_pressed(b) as u8 as f32);
        let snap = PadSnapshot {
            left_x: gp.value(Axis::LeftStickX),
            right: Vec2::new(gp.value(Axis::RightStickX), gp.value(Axis::RightStickY)),
            dpad_left: gp.is_pressed(Button::DPadLeft),
            dpad_right: gp.is_pressed(Button::DPadRight),
            jump: gp.is_pressed(Button::South) || gp.is_pressed(Button::LeftTrigger),
            fire: trig(Button::RightTrigger2).max(gp.is_pressed(Button::RightTrigger) as u8 as f32),
            block: trig(Button::LeftTrigger2).max(gp.is_pressed(Button::East) as u8 as f32),
            ability: gp.is_pressed(Button::West) || gp.is_pressed(Button::North),
        };
        map_pad(&snap, &mut p.aim, world, me, assist)
    }

    /// Short rumble on a pad (no-op when unsupported).
    pub fn rumble(&mut self, pad: usize, strength: f32, ms: u32) {
        use gilrs::ff::{BaseEffect, BaseEffectType, EffectBuilder, Replay, Ticks};
        let Some(g) = self.gilrs.as_mut() else { return };
        let Some(p) = self.pads.iter().find(|p| p.id == pad) else { return };
        if !g.gamepad(p.gid).is_ff_supported() || self.rumbles.len() >= 8 {
            return;
        }
        let magnitude = (strength.clamp(0.0, 1.0) * u16::MAX as f32) as u16;
        let effect = EffectBuilder::new()
            .add_effect(BaseEffect {
                kind: BaseEffectType::Strong { magnitude },
                scheduling: Replay { play_for: Ticks::from_ms(ms), ..Default::default() },
                envelope: Default::default(),
            })
            .gamepads(&[p.gid])
            .finish(g);
        if let Ok(effect) = effect
            && effect.play().is_ok()
        {
            self.rumbles.push(Rumble { effect, until: Instant::now() + Duration::from_millis(ms as u64 + 50) });
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        for r in self.rumbles.drain(..) {
            let _ = r.effect.stop();
        }
    }
}

/// One frame of a gamepad's state (what [`map_pad`] needs).
#[derive(Clone, Copy, Debug, Default)]
pub struct PadSnapshot {
    pub left_x: f32,
    pub right: Vec2,
    pub dpad_left: bool,
    pub dpad_right: bool,
    pub jump: bool,
    /// Trigger values 0..1 (digital buttons count as 1).
    pub fire: f32,
    pub block: f32,
    pub ability: bool,
}

/// Gamepad state -> sim input. `aim` is the pad's remembered right-stick direction.
pub fn map_pad(s: &PadSnapshot, aim_mem: &mut Option<Vec2>, world: &World, me: usize, assist: f32) -> PlayerInput {
    let me = me.min(world.players.len().saturating_sub(1));
    let pl = &world.players[me];
    let left = s.left_x < -STICK_DEAD || s.dpad_left;
    let right = s.left_x > STICK_DEAD || s.dpad_right;
    let mut b = 0;
    if s.jump {
        b |= button::JUMP;
    }
    if s.fire > 0.3 {
        b |= button::FIRE;
    }
    if s.block > 0.3 {
        b |= button::BLOCK;
    }
    if s.ability {
        b |= button::ABILITY;
    }
    if s.right.is_finite() && s.right.length() > AIM_DEAD {
        *aim_mem = Some(s.right.normalize());
    }
    // No aim yet: face the way we're moving, else keep the sim's aim.
    let mut aim = aim_mem.unwrap_or(if right {
        Vec2::X
    } else if left {
        -Vec2::X
    } else {
        pl.aim
    });
    if assist > 0.0 {
        aim = assisted(world, me, aim, assist);
    }
    let move_x = right as i8 - left as i8;
    let cursor = pl.pos + aim * 6.0;
    PlayerInput { move_x, buttons: b, aim: dmath::dir_to_aim(aim), ..Default::default() }.with_cursor(cursor, world.map.size)
}

/// Controller aim assist: pull the aim toward the closest enemy inside a cone.
pub fn assisted(world: &World, me: usize, aim: Vec2, strength: f32) -> Vec2 {
    let p = &world.players[me];
    let cone = 14f32.to_radians();
    let mut best: Option<(f32, Vec2)> = None;
    for (i, q) in world.players.iter().enumerate() {
        if i == me || !q.alive {
            continue;
        }
        let d = q.pos - p.pos;
        let len = d.length();
        if !(0.5..=30.0).contains(&len) {
            continue;
        }
        let dir = d / len;
        let ang = aim.angle_to(dir).abs();
        if ang < cone && best.is_none_or(|(a, _)| ang < a) {
            best = Some((ang, dir));
        }
    }
    match best {
        Some((_, dir)) => dmath::normalize_or(aim.lerp(dir, strength.clamp(0.0, 1.0) * 0.6), aim),
        None => aim,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss_sim::SimConfig;

    #[test]
    fn pad_mapping_deadzones_triggers_and_aim_memory() {
        let w = World::new(SimConfig { seed: 1, ..Default::default() });
        let mut mem = None;
        // Resting pad: nothing pressed, aim = the sim's current aim.
        let idle = map_pad(&PadSnapshot { left_x: 0.2, right: Vec2::new(0.1, 0.1), ..Default::default() }, &mut mem, &w, 0, 0.0);
        assert_eq!((idle.move_x, idle.buttons), (0, 0));
        assert_eq!(idle.aim, dmath::dir_to_aim(w.players[0].aim));
        assert!(mem.is_none(), "stick drift inside the deadzone doesn't aim");
        // Stick left, half-pulled trigger fires, light trigger doesn't block, face buttons.
        let s = PadSnapshot {
            left_x: -0.9,
            right: Vec2::new(0.0, 1.0),
            fire: 0.5,
            block: 0.2,
            jump: true,
            ability: true,
            ..Default::default()
        };
        let i = map_pad(&s, &mut mem, &w, 0, 0.0);
        assert_eq!(i.move_x, -1);
        assert_eq!(i.buttons, button::FIRE | button::JUMP | button::ABILITY);
        assert_eq!(i.aim, dmath::dir_to_aim(Vec2::Y), "right stick up aims up (world y is up)");
        // Releasing the right stick keeps the last aim; the d-pad moves too.
        let j = map_pad(&PadSnapshot { dpad_right: true, block: 1.0, ..Default::default() }, &mut mem, &w, 0, 0.0);
        assert_eq!((j.move_x, j.buttons), (1, button::BLOCK));
        assert_eq!(j.aim, i.aim);
        // Garbage axis values never produce NaN aims.
        let k = map_pad(&PadSnapshot { right: Vec2::new(f32::NAN, 1.0), ..Default::default() }, &mut mem, &w, 0, 0.0);
        assert_eq!(k.aim, i.aim);
    }

    #[test]
    fn aim_assist_only_bends_inside_the_cone() {
        let w = World::new(SimConfig { seed: 1, ..Default::default() });
        let d = (w.players[1].pos - w.players[0].pos).normalize();
        // Slightly off target: pulled closer.
        let off = Vec2::from_angle(0.15).rotate(d);
        let a = assisted(&w, 0, off, 1.0);
        assert!(a.angle_to(d).abs() < off.angle_to(d).abs());
        // Way off: untouched.
        let far = Vec2::from_angle(1.2).rotate(d);
        assert_eq!(assisted(&w, 0, far, 1.0), far);
        // Strength 0: untouched.
        assert_eq!(assisted(&w, 0, off, 0.0), off);
    }
}
