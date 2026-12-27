# Stargazer

100 space-themed cards built only from the engine's data primitives (mod API 1.7). It loads automatically from `./mods`; switch the
whole pack off under **MATCH SETTINGS > CARD PACKS**. Names and flavour text are original: rename them in `cards/stargazer.ron` whenever
you like, and keep the `id`s stable.

```sh
cargo run --release -- --cards0 stargazer:pocket_sun,stargazer:event_barrier
```

`unique` cards can be held once. Some cards act on a clock: "Pulse (every 5 s)" fires every five seconds of the round.

| Card | Category | Rarity | Effect |
|---|---|---|---|
| Tailwind | Mobility | Common | Mul(RunSpeed, 1.15), Mul(ReloadTime, 0.85), Mul(BlockCooldown, 0.9) |
| Hang Time | Projectile | Common | Mul(Damage, 1.5), Mul(BulletSpeed, 0.65), Mul(BulletGravity, 0.3), Mul(Lifetime, 1.8) |
| Slow Motion | Projectile | Common | Mul(ReloadTime, 0.55), Mul(BulletSpeed, 0.6), Mul(Lifetime, 2.0), Add(BulletGrowth, 0.2) |
| Stardust | Projectile | Common | Add(BulletGrowth, 0.35), Add(Ammo, 2.0), Add(ReloadTime, 0.25) |
| Lucky Star | Offense | Common | Add(CritChance, 0.3), Add(ReloadTime, 0.25) |
| Falling Star | Projectile | Common | Mul(BulletGravity, 1.6), Mul(Damage, 1.4), Add(Bounces, 1.0), Add(ReloadTime, 0.2) |
| Telescope | Offense | Common | Mul(Damage, 1.6), Mul(FireRate, 0.55), Mul(Spread, 0.3), Mul(MaxHp, 1.15) |
| Binary Star | Projectile | Common | Mul(Damage, 0.8); On Bounce: Split(count: 2, spread_deg: 30.0, damage_mul: 0.4, speed_mul: 1.0) |
| Moon Boots | Mobility | Common | Mul(JumpPower, 1.2), Add(AirJumps, 1.0), Mul(MaxHp, 1.15), Mul(BlockCooldown, 0.85) |
| Nebula Puff | Utility | Common | Mul(Damage, 0.75); On Expire: Field(field: Harm, radius: 1.6, seconds: 2.0, strength: 9.0) |
| Swerve | Projectile | Common | Add(Bounces, 1.0), Add(Steer, 1.5), Add(ReloadTime, 0.25) |
| Birthday Cake | Defense | Common | Add(Regen, 4.0), Mul(RunSpeed, 1.2), Mul(ReloadTime, 1.35) |
| Paper Crane | Projectile | Common | Add(BulletGravity, -0.6), Add(Ammo, 2.0), Mul(Damage, 0.85), Mul(Lifetime, 1.4) |
| Low Orbit | Projectile | Common | Add(Bounces, 2.0), Mul(BulletGravity, 0.3), Mul(Lifetime, 1.5) |
| Head Start | Mobility | Common | Mul(Damage, 1.35), Mul(RunSpeed, 1.2), Mul(BlockCooldown, 1.1) |
| Constellation | Projectile | Common | Add(BulletsPerShot, 2.0), Add(Spread, 14.0), Mul(Damage, 0.55), Add(Ammo, 1.0) |
| Sign of the Water Bearer | Utility | Common | Mul(MaxHp, 1.1); On Guard: Field(field: SlowPlayers, radius: 2.8, seconds: 2.5, strength: 0.45) |
| Sign of the Fish | Mobility | Common | Mul(MaxHp, 1.2), Mul(RunSpeed, 1.15) |
| Sign of the Ram | Offense | Common | Mul(Damage, 1.15), Add(ChaseSpeed, 0.25), Mul(Knockback, 1.4) |
| Sign of the Bull | Offense | Common | Mul(Damage, 1.3), Mul(MaxHp, 1.1), Mul(BlockCooldown, 1.2) |
| Sign of the Twins | Projectile | Common | Add(BulletsPerShot, 1.0), Add(Spread, 5.0), Mul(Damage, 0.65) |
| Sign of the Crab | Defense | Common | Mul(MaxHp, 1.15); On Hit: Heal(fraction: 0.2) |
| Sign of the Lion | Offense | Common | Mul(Damage, 1.15); On Hit: Haste(amount: 0.2, seconds: 1.5); On Kill: ChargeShot(damage_mul: 1.5, size_mul: 1.2) |
| Sign of the Maiden | Defense | Common | Mul(BlockCooldown, 0.8), Mul(MaxHp, 1.05) |
| Sign of the Scales | Defense | Common | Mul(MaxHp, 1.2), Mul(DamageCap, 0.8) |
| Sign of the Scorpion | Offense | Common | Mul(Damage, 0.9); On Hit: Burn(dps: 5.0, seconds: 3.0), Heal(fraction: 0.15) |
| Sign of the Archer | Projectile | Common | Mul(BulletSpeed, 1.5), Mul(BulletGravity, 0.7), Mul(Damage, 1.05) |
| Sign of the Goat | Mobility | Common | Mul(MaxHp, 1.15), Mul(JumpPower, 1.2) |
| Tidal Lock | Offense | Common | Mul(Damage, 1.15), Mul(Knockback, 0.3), Mul(FireRate, 0.9); On Hit: Slow(amount: 0.3, seconds: 0.8) |
| Slingshot Orbit | Projectile | Common | Mul(BulletGravity, 1.6), Mul(BulletSpeed, 1.35), Mul(BulletSize, 1.3) |
| Star Chart | Utility | Common | grants 1 random card(s), Mul(MaxHp, 1.05) |
| Hard Shell | Defense | Uncommon | Add(Regen, 5.0), Mul(RunSpeed, 0.95) |
| Murder of Crows | Utility | Uncommon | Add(Ammo, 5.0), Mul(FireRate, 1.15), Add(ReloadTime, 0.2) |
| Bird of Prey | Offense | Uncommon | Mul(Damage, 1.25), Mul(BulletSpeed, 1.4), Mul(Lifetime, 1.4), Add(ReloadTime, 0.2) |
| Itchy Bite | Offense | Uncommon | Mul(BulletSpeed, 1.3), Mul(BulletSize, 0.7), Add(ReloadTime, 0.3); On Hit: Heal(fraction: 0.45) |
| Seeing Stars | Utility | Uncommon | Add(Ammo, -1.0), Mul(ReloadTime, 0.85); On Hit: Freeze(seconds: 0.25), Slow(amount: 0.3, seconds: 0.8) |
| Panic Spray | Chaos | Uncommon | Mul(MaxHp, 0.95); On Hurt: Ring(count: 6, damage_mul: 0.3, speed_mul: 0.9) |
| Tidal Siphon | Defense | Uncommon | On Hit: Heal(fraction: 0.25), Silence(seconds: 0.8) |
| Show of Force | Defense | Uncommon | Mul(BlockCooldown, 1.15); On Pulse (every 5 s): AutoBlock(seconds: 0.4) |
| Golden Syrup | Utility | Uncommon | Add(ReloadTime, 0.3); On Hit: Slow(amount: 0.4, seconds: 1.2), Burn(dps: 6.0, seconds: 2.0) |
| Sugar Rush | Mobility | Uncommon | Mul(ReloadTime, 0.8); On Hit: Haste(amount: 0.3, seconds: 2.0); On Reload: Haste(amount: 0.3, seconds: 1.5) |
| Star Cluster | Projectile | Uncommon | Mul(Damage, 0.95); On Reload: Ring(count: 8, damage_mul: 0.4, speed_mul: 0.9) |
| Pop Pop Pop | Projectile | Uncommon | Add(Bounces, 1.0), Mul(Damage, 0.85); On Bounce: Explode(radius: 1.7, damage: 12.0, knockback: 5.0) |
| Autopilot | Projectile | Uncommon | Add(Homing, 4.0), Mul(Damage, 0.7), Mul(Lifetime, 0.8), Mul(BulletGravity, 0.4) |
| Long-Tailed Comet | Projectile | Uncommon | Mul(BulletSpeed, 1.5), Mul(Trail, 2.0); On Reload: ChargeShot(damage_mul: 1.5, size_mul: 1.3) |
| Meteor Strike | Offense | Uncommon | Mul(Damage, 1.1), Add(ReloadTime, 0.2); On Reload: ChargeShot(damage_mul: 1.7, size_mul: 1.6); On Hit: Explode(radius: 1.6, damage: 8.0, knockback: 6.0) |
| Heavy Matter | Offense | Uncommon | Mul(MaxHp, 1.2), Mul(Damage, 1.1), Mul(Lifetime, 1.4); On Hit: Pull(radius: 3.0, speed: 6.0) |
| Will-o'-Wisp | Offense | Uncommon | Mul(RunSpeed, 1.15); On Expire: Field(field: Harm, radius: 1.4, seconds: 1.8, strength: 10.0); On Hit: Burn(dps: 6.0, seconds: 2.0) |
| Asteroid Belt | Defense | Uncommon | Mul(Damage, 1.1); On Reload: Field(field: Harm, radius: 2.2, seconds: 2.5, strength: 16.0, follow: true) |
| Space Glue | Utility | Uncommon | Add(Bounces, -1.0); On Hit: Slow(amount: 0.5, seconds: 1.6); On Expire: Field(field: SlowPlayers, radius: 1.8, seconds: 2.0, strength: 0.5) |
| Halo of Rain | Defense | Uncommon | Mul(MaxHp, 1.05); On Guard: Field(field: Mend, radius: 1.6, seconds: 4.0, strength: 7.0, follow: true) |
| Event Barrier | Defense | Uncommon | Mul(BlockCooldown, 1.2); On Guard: Field(field: Erase, radius: 1.9, seconds: 1.2, strength: 0.0, follow: true) |
| Ring Around | Projectile | Uncommon | Add(Bounces, 1.0), Mul(Damage, 0.85); On Expire: Ring(count: 3, damage_mul: 0.12, speed_mul: 0.6) |
| Radio Ping | Utility | Uncommon | Mul(Damage, 1.1); On Bounce: Zap(range: 5.0, damage: 9.0) |
| Wish Granted | Projectile | Uncommon | Add(Bounces, 1.0), Add(BounceSeek, 1.0), Mul(BulletSpeed, 1.25), Mul(Damage, 0.8) |
| Sealed Fate | Utility | Uncommon | Mul(Damage, 0.9); On Hit: Silence(seconds: 1.4) |
| Order Up | Utility | Uncommon | Mul(ReloadTime, 0.75); On Empty: Zap(range: 7.0, damage: 9.0); On Reload: Zap(range: 7.0, damage: 9.0) |
| Solar Flare | Offense | Uncommon | Mul(ReloadTime, 0.8); On Empty: Field(field: Harm, radius: 3.0, seconds: 2.0, strength: 12.0) |
| Uncertainty | Mobility | Uncommon | Mul(BlockCooldown, 1.1); On Hurt: Blink(distance: 3.5); On Guard: Blink(distance: 5.5) |
| Photocopy | Projectile | Uncommon | Mul(Damage, 0.85); On Hit: Bolt(damage_frac: 0.4, speed: 30.0) |
| Sound Barrier | Mobility | Rare | Mul(RunSpeed, 1.45), Mul(JumpPower, 1.15), Mul(BlockCooldown, 0.7), Mul(MaxHp, 0.7) |
| Spy Satellite | Projectile | Rare | Add(Homing, 2.5), Add(Drill, 3.0), Mul(FireRate, 0.7) |
| Live Wire | Defense | Rare | Mul(BlockCooldown, 0.85); On Guard: Zap(range: 6.0, damage: 8.0), FreezeArea(radius: 3.0, seconds: 0.5) |
| Quick Holster | Offense | Rare | Mul(MaxHp, 1.1); On Guard: Bolt(damage_frac: 0.7, speed: 34.0), Reload(bullets: 1) |
| Sparkler | Offense | Rare | Mul(FireRate, 3.0), Add(FullAuto, 1.0), Add(Ammo, 9.0), Mul(Damage, 0.35), Add(Spread, 6.0); On Hit: Burn(dps: 3.0, seconds: 1.0) |
| Grand Conjunction | Utility | Rare | Mul(Damage, 1.1), Mul(MaxHp, 1.1), Mul(FireRate, 1.1), Mul(BulletSpeed, 1.1), Mul(RunSpeed, 1.1), Mul(ReloadTime, 0.9), Mul(BlockCooldown, 0.9), Add(Regen, 1.0) |
| Aurora | Chaos | Rare | Mul(MaxHp, 1.1); On Pulse (every 8 s): ChargeShot(damage_mul: 2.0, size_mul: 1.3); On Pulse (every 8 s): Reload(bullets: 0); On Pulse (every 8 s): Haste(amount: 0.8, seconds: 2.0); On Pulse (every 8 s): Shield(amount: 40.0, seconds: 2.0), Heal(flat: 10.0) |
| Ignition Sequence | Offense | Rare | Mul(BlockCooldown, 1.15); On Hit: Burn(dps: 9.0, seconds: 3.0); On Guard: Field(field: Harm, radius: 3.0, seconds: 1.5, strength: 20.0) |
| Lighthouse Star | Offense | Rare | Mul(Damage, 0.9); On Hit: Explode(radius: 2.0, damage: 10.0, knockback: 2.0), Slow(amount: 0.3, seconds: 1.0); On Expire: Explode(radius: 2.0, damage: 10.0, knockback: 2.0) |
| Bright Core | Defense | Rare | On Hit: Field(field: Harm, radius: 2.2, seconds: 1.5, strength: 10.0); On Guard: Drain(radius: 4.0, damage: 10.0, heal: 1.5) |
| Photosynthesis | Defense | Rare | Mul(RunSpeed, 1.15); On Still: Heal(max_hp_frac: 0.08); On Pulse (every 3 s): Heal(flat: 4.0) |
| Hornet's Nest | Chaos | Rare | Add(Homing, 1.5), Mul(BlockCooldown, 1.25); On Guard: Ring(count: 6, damage_mul: 0.35, speed_mul: 0.6) |
| Heart Shield | Defense | Rare | Mul(BlockCooldown, 1.2); On Guard: Heal(max_hp_frac: 0.12), Field(field: Erase, radius: 1.7, seconds: 0.9, strength: 0.0, follow: true) |
| Steady Pulse | Defense | Rare | On Pulse (every 6 s): Heal(flat: 20.0), ReduceCooldown(block_frac: 1.0) |
| Second Helping | Offense | Rare | Mul(MaxHp, 1.15); On Hit: Drain(radius: 2.0, max_hp_frac: 0.06, heal: 1.0) |
| Bass Drop | Defense | Rare | Mul(MaxHp, 1.1); On Hit: Heal(fraction: 0.15), Explode(radius: 1.8, damage: 5.0, knockback: 10.0) |
| Resonant Heart | Utility | Rare | On Pulse (every 3 s): FreezeArea(radius: 3.0, seconds: 0.25), Silence(radius: 3.0, seconds: 0.6) |
| Honey Trap | Defense | Rare | Mul(MaxHp, 1.1); On Hit: Heal(fraction: 0.5), Pull(radius: 2.5, speed: 7.0) |
| Missing Mass | Offense | Rare | Mul(BulletSpeed, 0.45), Mul(Lifetime, 2.0), Mul(BulletSize, 1.8), Mul(BulletGravity, 0.1); On Hit: Field(field: Harm, radius: 2.0, seconds: 2.5, strength: 16.0) |
| Carrion Call | Defense | Rare | Mul(Damage, 0.85); On Pulse (every 2 s): Drain(radius: 4.0, damage: 8.0, heal: 1.0); On Kill: Heal(max_hp_frac: 0.5) |
| Frozen Comet | Utility | Rare | Mul(Damage, 0.8); On Hit: Slow(amount: 0.4, seconds: 1.2); On Bounce: Split(count: 3, spread_deg: 40.0, damage_mul: 0.3, speed_mul: 0.9) |
| Pumpkin Patch | Chaos | Rare | Add(Bounces, 4.0), Mul(BulletSize, 1.4), Mul(Damage, 0.8), Mul(BulletSpeed, 0.85); On Expire: Explode(radius: 2.2, damage: 14.0, knockback: 7.0) |
| Winter Kiss | Utility | Rare | On Hit: Heal(fraction: 0.25), Field(field: SlowPlayers, radius: 2.4, seconds: 2.0, strength: 0.5), Field(field: Mend, radius: 2.4, seconds: 2.0, strength: 5.0) |
| Cupid's Aim | Offense | Rare | Add(CritChance, 0.2), Mul(MaxHp, 1.15); On Hit: Heal(fraction: 0.35) |
| Clean Slate | Utility | Rare | Mul(MaxHp, 1.15); On Guard: ClearEnemyProjectiles; On RoundStart: Shield(amount: 50.0, seconds: 8.0) |
| Solar Battery | Utility | Rare | Mul(MaxHp, 1.2), Add(ReloadTime, 0.15); On Empty: FreezeArea(radius: 2.8, seconds: 0.4); On Reload: FreezeArea(radius: 2.8, seconds: 0.4), Zap(range: 5.0, damage: 8.0) |
| Boarding Party | Defense | Rare | Mul(MaxHp, 1.1), Mul(RunSpeed, 0.92); On Empty: Shield(amount: 20.0, seconds: 2.0); On Reload: Ring(count: 5, damage_mul: 0.25, speed_mul: 0.9) |
| Enchanted Rounds | Projectile | Rare | Mul(Damage, 1.2), Mul(BulletSpeed, 1.2), Add(Bounces, 3.0), Add(BounceDamage, 0.1) |
| Ink Cloud | Chaos | Rare | Add(Bounces, 1.0), Mul(Damage, 0.95); On Hit: Silence(seconds: 0.8), Slow(amount: 0.3, seconds: 1.5); On Hurt: Cloak(seconds: 1.0), Haste(amount: 0.4, seconds: 1.0) |
| Sympathetic Hum | Offense | Rare | Mul(FireRate, 0.9); On Hit: Zap(range: 6.0, damage: 9.0), ReduceCooldown(block_frac: 0.15, ability_frac: 0.1) |
| The One | Offense | Rare | Mul(Damage, 3.0), Mul(Ammo, 0.0), Mul(BulletSize, 1.8), Mul(BulletGravity, 0.3), Mul(ReloadTime, 0.7) |
| Rocket Exhaust | Offense | Rare | Mul(FireRate, 6.0), Add(FullAuto, 1.0), Add(Ammo, 30.0), Mul(Damage, 0.12), Mul(Lifetime, 0.17), Mul(BulletSize, 1.8), Add(Spread, 10.0), Mul(Knockback, 0.15); On Hit: Burn(dps: 14.0, seconds: 2.0) |
| Hunter Probe | Projectile | Rare | Add(Homing, 8.0), Mul(Damage, 0.5), Mul(Lifetime, 1.4), Mul(BulletGravity, 0.0), Mul(BulletSpeed, 0.7), Add(Ammo, 2.0) |
| Pocket Sun | Offense | Rare | Add(Drill, 30.0), Mul(BulletSize, 3.0), Mul(BulletSpeed, 0.35), Mul(BulletGravity, 0.0), Mul(Lifetime, 1.6), Add(Pierce, 2.0), Mul(FireRate, 0.6); On Hit: Burn(dps: 12.0, seconds: 3.0) |
| Cosmic Egg | Chaos | Rare | grants 2 random card(s), Mul(MaxHp, 0.95) |
| Escape Velocity | Mobility | Rare | Mul(RunSpeed, 1.6), Mul(MaxHp, 1.5), Add(Regen, 4.0), Add(AirJumps, 1.0), Mul(Damage, 0.85) |
| Corona | Defense | Rare | Mul(BlockCooldown, 1.25); On Guard: Ring(count: 8, damage_mul: 0.8, speed_mul: 0.9) |
| Red Giant | Defense | Rare | Mul(MaxHp, 1.3), Mul(PlayerSize, 1.25); On Pulse (every 5 s): Shield(amount: 35.0, seconds: 3.0) |
| Golden Scarab | Defense | Rare | Add(Revives, 1.0), Add(Regen, 3.0), Mul(MaxHp, 0.85); On Hurt: Field(field: Harm, radius: 1.8, seconds: 1.5, strength: 14.0, follow: true) |
| Full Moon | Chaos | Rare | Mul(BulletGravity, 0.4), Mul(JumpPower, 1.15); On Pulse (every 4 s): Pull(radius: 8.0, speed: 10.0); On Pulse (every 4 s): Drain(radius: 4.0, damage: 14.0) |
