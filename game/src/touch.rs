//! Touchscreen controls: twin sticks plus a few buttons, drawn over the match.
//!
//! * **Left half:** a floating stick that appears under the thumb. Left / right runs; pushing it up jumps
//!   (hold for height, wall-jump off walls).
//! * **Right half:** a floating aim stick. The sim aims where it points and fires while it is deflected.
//! * **Buttons** (touches that start on one keep it until released): JUMP, BLOCK (tap = parry, hold =
//!   block), ABILITY and a small PAUSE.
//!
//! The state machine is plain data (no windowing types), so it is unit-tested below. Menus and the
//! card-pick screens don't use it: there a tap is a click (see `app.rs`).

use glam::Vec2;
use ss_render::Renderer;
use ss_render::text::TextBatch;
use ss_render::ui::{XInst, uik};
use ss_sim::{PlayerInput, World, button};

use crate::input::assisted;

/// Stick travel as a fraction of the screen height.
const STICK_R: f32 = 0.13;
/// Move stick: horizontal dead zone / push-up-to-jump threshold, as a fraction of the stick travel.
const MOVE_DEAD: f32 = 0.28;
const JUMP_PUSH: f32 = 0.62;
/// Aim stick: below this deflection the aim is kept but nothing fires.
const FIRE_DEAD: f32 = 0.34;
/// Extra reach around a button that still counts as a hit (fingers are fat).
const HIT_SLOP: f32 = 1.3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Btn {
    Jump,
    Block,
    Ability,
    Pause,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Move,
    Aim,
    Button(Btn),
}

#[derive(Clone, Copy, Debug)]
struct Finger {
    id: u64,
    role: Role,
    origin: Vec2,
    pos: Vec2,
}

/// A finger on a menu: a tap clicks where it began, a drag turns into Up / Down / Left / Right steps.
#[derive(Clone, Copy, Debug)]
pub struct Swipe {
    pub id: u64,
    pub start: Vec2,
    /// Position the next step is measured from (moves by one step each time one is emitted).
    pub anchor: Vec2,
    /// Moved far enough to be a swipe (so letting go isn't a click).
    pub dragged: bool,
}

impl Swipe {
    pub fn new(id: u64, pos: Vec2) -> Self {
        Self { id, start: pos, anchor: pos, dragged: false }
    }

    /// Menu steps for a finger now at `pos` (`step` = pixels per step). Dragging up moves the selection down.
    pub fn drag(&mut self, pos: Vec2, step: f32) -> Vec<crate::input::Action> {
        use crate::input::Action;
        let mut out = Vec::new();
        if (pos - self.start).length() > step * 0.35 {
            self.dragged = true;
        }
        while pos.y - self.anchor.y <= -step {
            self.anchor.y -= step;
            out.push(Action::Down);
        }
        while pos.y - self.anchor.y >= step {
            self.anchor.y += step;
            out.push(Action::Up);
        }
        while pos.x - self.anchor.x >= step * 1.5 {
            self.anchor.x += step * 1.5;
            out.push(Action::Right);
        }
        while pos.x - self.anchor.x <= -step * 1.5 {
            self.anchor.x -= step * 1.5;
            out.push(Action::Left);
        }
        out
    }
}

/// Screen layout for a given surface size.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub w: f32,
    pub h: f32,
}

impl Layout {
    pub fn new(size: (u32, u32)) -> Self {
        Self { w: size.0 as f32, h: size.1 as f32 }
    }

    pub fn stick_r(&self) -> f32 {
        STICK_R * self.h
    }

    /// Centre and radius of a button.
    pub fn button(&self, b: Btn) -> (Vec2, f32) {
        let (w, h) = (self.w, self.h);
        match b {
            Btn::Jump => (Vec2::new(0.115 * h, 0.5 * h), 0.075 * h),
            Btn::Block => (Vec2::new(w - 0.115 * h, 0.5 * h), 0.075 * h),
            Btn::Ability => (Vec2::new(w - 0.115 * h, 0.29 * h), 0.075 * h),
            Btn::Pause => (Vec2::new(w - 0.06 * h, 0.06 * h), 0.04 * h),
        }
    }

    fn button_at(&self, p: Vec2) -> Option<Btn> {
        [Btn::Pause, Btn::Jump, Btn::Block, Btn::Ability].into_iter().find(|&b| {
            let (c, r) = self.button(b);
            p.distance(c) <= r * HIT_SLOP
        })
    }
}

/// What the sticks and buttons currently say, ready to merge into a [`PlayerInput`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TouchInput {
    pub move_x: i8,
    pub jump: bool,
    pub fire: bool,
    pub block: bool,
    pub ability: bool,
    /// World-space aim direction (y up) while the aim stick is held (or the last one, see `Touch::aim`).
    pub aim: Option<Vec2>,
}

#[derive(Default)]
pub struct Touch {
    /// A touchscreen is in use: draw the controls and route gameplay through them.
    pub enabled: bool,
    /// The last pointer input was a touch (a mouse move or key press clears it on hybrid devices).
    pub prefer: bool,
    fingers: Vec<Finger>,
    /// Last aim direction, kept after the aim stick is released.
    aim_mem: Option<Vec2>,
    pause_tapped: bool,
    /// Menu swipe in progress.
    swipe: Option<Swipe>,
}

impl Touch {
    /// A touch began. Returns true when it began on the gameplay controls.
    pub fn start(&mut self, id: u64, pos: Vec2, lay: &Layout) {
        self.enabled = true;
        self.prefer = true;
        self.fingers.retain(|f| f.id != id);
        let role = match lay.button_at(pos) {
            Some(b) => Role::Button(b),
            None if pos.x < lay.w * 0.5 => Role::Move,
            None => Role::Aim,
        };
        // One finger per stick: a second touch on the same side takes over.
        if matches!(role, Role::Move | Role::Aim) {
            self.fingers.retain(|f| f.role != role);
        }
        self.fingers.push(Finger { id, role, origin: pos, pos });
    }

    pub fn moved(&mut self, id: u64, pos: Vec2) {
        if let Some(f) = self.fingers.iter_mut().find(|f| f.id == id) {
            f.pos = pos;
        }
    }

    pub fn end(&mut self, id: u64, cancelled: bool) {
        if let Some(k) = self.fingers.iter().position(|f| f.id == id) {
            let f = self.fingers.remove(k);
            if f.role == Role::Button(Btn::Pause) && !cancelled {
                self.pause_tapped = true;
            }
        }
    }

    /// Lift every control finger (focus lost, a menu opened).
    pub fn release_all(&mut self) {
        self.fingers.clear();
    }

    pub fn holding(&self) -> bool {
        !self.fingers.is_empty()
    }

    /// The pause button was tapped since the last call.
    pub fn take_pause(&mut self) -> bool {
        std::mem::take(&mut self.pause_tapped)
    }

    pub fn swipe_mut(&mut self) -> &mut Option<Swipe> {
        &mut self.swipe
    }

    fn stick(&self, role: Role, lay: &Layout) -> Option<Vec2> {
        let f = self.fingers.iter().find(|f| f.role == role)?;
        let r = lay.stick_r();
        let d = (f.pos - f.origin) / r;
        Some(if d.length() > 1.0 { d.normalize() } else { d })
    }

    fn held(&self, b: Btn) -> bool {
        self.fingers.iter().any(|f| f.role == Role::Button(b))
    }

    /// Current state. `y` of the sticks is flipped to world orientation (up = +y).
    pub fn input(&mut self, lay: &Layout) -> TouchInput {
        let mut t = TouchInput::default();
        if let Some(m) = self.stick(Role::Move, lay) {
            t.move_x = if m.x > MOVE_DEAD {
                1
            } else if m.x < -MOVE_DEAD {
                -1
            } else {
                0
            };
            t.jump = -m.y > JUMP_PUSH;
        }
        if let Some(a) = self.stick(Role::Aim, lay) {
            let up = Vec2::new(a.x, -a.y);
            if up.length() > FIRE_DEAD {
                self.aim_mem = Some(up.normalize());
                t.fire = true;
            }
        }
        t.aim = self.aim_mem;
        t.jump |= self.held(Btn::Jump);
        t.block = self.held(Btn::Block);
        t.ability = self.held(Btn::Ability);
        t
    }

    /// Fold the touch state into a keyboard-derived input. `me` is the player; `assist` (0..1) is the aim assist.
    pub fn merge(&mut self, base: PlayerInput, world: &World, me: usize, lay: &Layout, assist: f32) -> PlayerInput {
        let t = self.input(lay);
        let me = me.min(world.players.len().saturating_sub(1));
        let mut b = base.buttons;
        if t.jump {
            b |= button::JUMP;
        }
        if t.fire {
            b |= button::FIRE;
        }
        if t.block {
            b |= button::BLOCK;
        }
        if t.ability {
            b |= button::ABILITY;
        }
        let move_x = if t.move_x != 0 { t.move_x } else { base.move_x };
        let mut out = PlayerInput { move_x, buttons: b, ..base };
        if self.prefer {
            // No aim yet: face the way we're running, else keep the sim's aim (like a gamepad).
            let p = &world.players[me];
            let mut aim = t.aim.unwrap_or(match move_x {
                1 => Vec2::X,
                -1 => Vec2::NEG_X,
                _ => p.aim,
            });
            if assist > 0.0 && t.aim.is_some() {
                aim = assisted(world, me, aim, assist);
            }
            out.aim = ss_core::dmath::dir_to_aim(aim);
            out = out.with_cursor(p.pos + aim * 6.0, world.map.size);
        }
        out
    }

    /// Draw the sticks and buttons.
    pub fn draw(&self, r: &mut Renderer, lay: &Layout) {
        let u = (lay.h / 540.0).max(0.6);
        let ring = [1.0, 1.0, 1.0, 0.28];
        let fill = [0.05, 0.07, 0.14, 0.34];
        // Idle hint where the sticks will appear, so a new player sees the layout.
        for (role, c) in
            [(Role::Move, Vec2::new(0.2 * lay.h * 1.15, lay.h * 0.78)), (Role::Aim, Vec2::new(lay.w - 0.2 * lay.h * 1.15, lay.h * 0.78))]
        {
            let live = self.fingers.iter().find(|f| f.role == role);
            let (base, knob) = match live {
                Some(f) => (f.origin, f.origin + (f.pos - f.origin).clamp_length_max(lay.stick_r())),
                None => (c, c),
            };
            let a = if live.is_some() { 1.0 } else { 0.55 };
            disc(r, base, lay.stick_r(), [fill[0], fill[1], fill[2], fill[3] * a], [ring[0], ring[1], ring[2], ring[3] * a]);
            let knob_col = if role == Role::Aim { [1.0, 0.55, 0.45, 0.55 * a] } else { [0.55, 0.85, 1.0, 0.55 * a] };
            disc(r, knob, lay.stick_r() * 0.42, knob_col, [1.0, 1.0, 1.0, 0.45 * a]);
        }
        for (b, label) in [(Btn::Jump, "JUMP"), (Btn::Block, "BLOCK"), (Btn::Ability, "SKILL"), (Btn::Pause, "")] {
            let (c, rad) = lay.button(b);
            let down = self.held(b);
            let f = if down { 0.62 } else { 0.34 };
            let col = [0.05 + 0.4 * down as u8 as f32, 0.07 + 0.4 * down as u8 as f32, 0.14 + 0.4 * down as u8 as f32, f];
            disc(r, c, rad, col, [1.0, 1.0, 1.0, 0.5]);
            if b == Btn::Pause {
                let bar = Vec2::new(rad * 0.16, rad * 0.42);
                for dx in [-0.3, 0.3] {
                    r.extras.ui.panel(c + Vec2::new(dx * rad, 0.0), bar, [1.0, 1.0, 1.0, 0.75], [0.0; 4]);
                }
            } else {
                let scale = (u * 1.5).round().max(1.0);
                let w = TextBatch::width(label, scale);
                r.text.draw(c.x - w * 0.5, c.y - 4.0 * scale, scale, [1.0, 1.0, 1.0, 0.85], label);
            }
        }
    }
}

/// A translucent disc with a ring (`uik::DISC`).
fn disc(r: &mut Renderer, c: Vec2, radius: f32, fill: [f32; 4], ring: [f32; 4]) {
    r.extras.ui.push(XInst { a: [c.x, c.y, radius, radius], b: fill, c: [uik::DISC, 0.0, 0.0, 0.0], d: ring });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss_sim::SimConfig;

    fn lay() -> Layout {
        Layout::new((2400, 1080))
    }

    #[test]
    fn left_stick_runs_and_pushing_up_jumps() {
        let l = lay();
        let mut t = Touch::default();
        t.start(1, Vec2::new(300.0, 800.0), &l);
        assert_eq!(t.input(&l), TouchInput::default(), "no drag yet: standing still");
        t.moved(1, Vec2::new(300.0 + l.stick_r() * 0.8, 800.0));
        let i = t.input(&l);
        assert_eq!((i.move_x, i.jump), (1, false));
        t.moved(1, Vec2::new(300.0 - l.stick_r() * 0.5, 800.0 - l.stick_r() * 0.9));
        let i = t.input(&l);
        assert_eq!((i.move_x, i.jump), (-1, true));
        t.end(1, false);
        assert_eq!(t.input(&l), TouchInput::default());
    }

    #[test]
    fn aim_stick_fires_when_deflected_and_remembers_the_aim() {
        let l = lay();
        let mut t = Touch::default();
        t.start(7, Vec2::new(2000.0, 800.0), &l);
        t.moved(7, Vec2::new(2000.0, 800.0 - l.stick_r() * 0.1));
        let i = t.input(&l);
        assert!(!i.fire && i.aim.is_none(), "inside the dead zone nothing fires or aims");
        t.moved(7, Vec2::new(2000.0 + l.stick_r(), 800.0 - l.stick_r()));
        let i = t.input(&l);
        assert!(i.fire);
        let a = i.aim.unwrap();
        assert!(a.x > 0.0 && a.y > 0.0, "up-right on screen is up-right in the world (y up)");
        t.end(7, false);
        let i = t.input(&l);
        assert!(!i.fire);
        assert_eq!(i.aim, Some(a), "the last aim is kept");
    }

    #[test]
    fn buttons_hold_for_the_finger_and_two_thumbs_work_together() {
        let l = lay();
        let mut t = Touch::default();
        let (block, _) = l.button(Btn::Block);
        t.start(1, block, &l);
        t.start(2, Vec2::new(300.0, 900.0), &l);
        t.moved(2, Vec2::new(300.0 + l.stick_r(), 900.0));
        let i = t.input(&l);
        assert!(i.block && i.move_x == 1);
        // Dragging the button finger away doesn't turn it into an aim stick.
        t.moved(1, Vec2::new(2000.0, 500.0));
        let i = t.input(&l);
        assert!(i.block && !i.fire);
        t.end(1, false);
        assert!(!t.input(&l).block);
    }

    #[test]
    fn pause_is_a_tap_on_release_and_cancel_ignores_it() {
        let l = lay();
        let mut t = Touch::default();
        let (p, _) = l.button(Btn::Pause);
        t.start(3, p, &l);
        assert!(!t.take_pause(), "not until released");
        t.end(3, false);
        assert!(t.take_pause());
        assert!(!t.take_pause());
        t.start(4, p, &l);
        t.end(4, true);
        assert!(!t.take_pause());
    }

    #[test]
    fn merge_overrides_the_keyboard_only_while_touch_is_preferred() {
        let l = lay();
        let w = World::new(SimConfig { seed: 1, ..Default::default() });
        let mut t = Touch::default();
        t.start(7, Vec2::new(2000.0, 800.0), &l);
        t.moved(7, Vec2::new(2000.0 - l.stick_r(), 800.0));
        let base = PlayerInput { move_x: -1, buttons: button::ABILITY, aim: 123, ..Default::default() };
        let out = t.merge(base, &w, 0, &l, 0.0);
        assert_eq!(out.buttons, button::ABILITY | button::FIRE, "keyboard buttons stay, touch fire is added");
        assert_eq!(out.move_x, -1);
        assert_eq!(out.aim, ss_core::dmath::dir_to_aim(Vec2::NEG_X));
        t.prefer = false;
        assert_eq!(t.merge(base, &w, 0, &l, 0.0).aim, 123, "a mouse took over: its aim wins");
        // Running without ever aiming: face the way we run.
        let mut fresh = Touch::default();
        fresh.start(1, Vec2::new(300.0, 800.0), &l);
        fresh.moved(1, Vec2::new(300.0 - l.stick_r(), 800.0));
        let out = fresh.merge(PlayerInput::default(), &w, 0, &l, 0.0);
        assert_eq!((out.move_x, out.aim), (-1, ss_core::dmath::dir_to_aim(Vec2::NEG_X)));
    }

    #[test]
    fn menu_swipes_step_and_only_count_as_drags_once_moved() {
        use crate::input::Action;
        let mut s = Swipe::new(1, Vec2::new(500.0, 500.0));
        assert!(s.drag(Vec2::new(502.0, 498.0), 100.0).is_empty());
        assert!(!s.dragged, "a wobbling tap is still a tap");
        let steps = s.drag(Vec2::new(500.0, 290.0), 100.0);
        assert_eq!(steps, vec![Action::Down, Action::Down], "dragging up moves the selection down");
        assert!(s.dragged);
        assert_eq!(s.drag(Vec2::new(500.0, 480.0), 100.0), vec![Action::Up]);
        assert_eq!(s.drag(Vec2::new(720.0, 480.0), 100.0), vec![Action::Right]);
    }
}
