# Classic Arsenal

97 genre-staple arena-shooter card effects (glass cannon, shotgun spread, lifesteal, poison, stuns,
block payoffs and so on), built only from the engine's data primitives. The names and flavour text are
original working titles: rename them in `cards/arsenal.ron` whenever you like (keep the `id`s stable so
saved loadouts and `--cards0` flags keep working).

Loads automatically from `./mods`. Try a few: 

```sh
cargo run --release -- --cards0 classic_arsenal:paper_tiger,classic_arsenal:detonator_tips
```

The last 20 cards use the mod API 1.5 primitives (sim version 8): `Pierce`, `BulletGrowth`, `PlayerSize`, `Regen`,
`DelayedDamage` and `Revives` stats, and the `FreezeArea`, `Blink` and `Cloak` actions. See `MODDING.md`.

| Card | Category | Effect |
|---|---|---|
| Paper Tiger | Offense | Mul(Damage, 2.0), Mul(MaxHp, 0.6) |
| Measure Twice | Offense | Mul(Damage, 1.7), Mul(FireRate, 0.65), Add(ReloadTime, 0.5) |
| Compression | Offense | Add(Ammo, -2.0), Mul(Damage, 1.5), Mul(BulletSize, 1.2) |
| Crank It | Offense | Mul(BulletSpeed, 1.6), Mul(Damage, 1.3), Mul(FireRate, 0.75) |
| Detonator Tips | Offense | Mul(FireRate, 0.8); On Hit: Explode(radius: 2.4, damage: 22.0, knockback: 8.0) |
| Venom Tips | Offense | Mul(Damage, 0.7); On Hit: Burn(dps: 9.0, seconds: 4.0) |
| Smog Rounds | Offense | Mul(Damage, 0.85); On Hit: Burn(dps: 6.0, seconds: 3.0), Field(field: SlowPlayers, radius: 2.2, seconds: 2.5, strength: 0.35) |
| Delay Charges | Offense | On Hit: Fuse(delay: 1.0, radius: 2.0, damage: 20.0) |
| Finisher | Offense | On Kill: ChargeShot(damage_mul: 2.0, size_mul: 1.5), Reload(bullets: 0) |
| Hose Down | Offense | Mul(FireRate, 3.5), Add(Ammo, 8.0), Mul(Damage, 0.3), Add(Spread, 14.0), Mul(BulletSize, 0.7), Add(FullAuto, 1.0) |
| Pellet Storm | Projectile | Add(BulletsPerShot, 5.0), Add(Spread, 38.0), Mul(Damage, 0.4), Mul(Lifetime, 0.6), Add(ReloadTime, 0.3) |
| Volley Fire | Projectile | Add(BulletsPerShot, 3.0), Add(Spread, 8.0), Mul(Damage, 0.55), Add(Ammo, 2.0) |
| Fat Slugs | Projectile | Mul(BulletSize, 1.9), Mul(Damage, 1.15), Mul(BulletSpeed, 0.85) |
| Superball | Projectile | Add(Bounces, 3.0), Mul(Damage, 1.1), Mul(Lifetime, 1.3) |
| Rattlebox | Projectile | Add(Bounces, 6.0), Mul(Damage, 0.75), Mul(Lifetime, 2.0) |
| Wall Snipe | Projectile | Add(Bounces, 2.0); On Bounce: Bolt(damage_frac: 0.5, speed: 40.0) |
| Bloodhound Rounds | Projectile | Add(Homing, 3.0), Mul(BulletSpeed, 0.9) |
| Hypervelocity | Projectile | Mul(BulletSpeed, 2.0), Mul(BulletGravity, 0.4), Mul(Trail, 1.5) |
| Snap Shot | Projectile | Mul(BulletSpeed, 1.4), Mul(ReloadTime, 0.8) |
| Lobber | Projectile | Mul(BulletGravity, 2.5), Mul(Damage, 1.35), Mul(BulletSize, 1.3); On Expire: Explode(radius: 1.8, damage: 12.0, knockback: 5.0) |
| Splinter Shot | Projectile | On Hit: Ring(count: 5, damage_mul: 0.3, speed_mul: 0.9) |
| Heavyweight | Defense | Mul(MaxHp, 1.8), Mul(RunSpeed, 0.9) |
| Guard Duty | Defense | Mul(BlockCooldown, 0.7), Mul(MaxHp, 1.2) |
| Steady Hand | Defense | Mul(MaxHp, 1.35), Mul(BulletSpeed, 1.3) |
| Siphon Tips | Defense | On Hit: Heal(fraction: 0.35) |
| Tick Bite | Defense | Mul(Damage, 0.9); On Hit: Heal(fraction: 0.25), Burn(dps: 5.0, seconds: 3.0) |
| Scrapper | Defense | Mul(MaxHp, 1.15); On Hit: Heal(flat: 3.0); On Kill: Heal(max_hp_frac: 0.25) |
| Bramble Hide | Defense | On Hurt: Zap(range: 9.0, damage: 10.0) |
| Cold Shoulder | Defense | On Hurt: Slow(amount: 0.4, seconds: 2.0) |
| Damage Ceiling | Defense | Mul(DamageCap, 0.4), Mul(MaxHp, 1.1) |
| Block Party | Defense | On Block: Fuse(delay: 0.8, radius: 2.6, damage: 25.0) |
| Static Purge | Defense | Mul(BlockCooldown, 1.15); On Block: ClearEnemyProjectiles, Zap(range: 6.0, damage: 6.0) |
| Payback Round | Defense | On Block: ChargeShot(damage_mul: 1.6, size_mul: 1.3) |
| Thunder Stance | Defense | On Block: Explode(radius: 3.5, damage: 8.0, knockback: 22.0) |
| Backblast | Defense | Mul(BlockCooldown, 1.25); On Block: Explode(radius: 4.0, damage: 35.0, knockback: 14.0) |
| Sonar Ping | Defense | On Block: Bolt(damage_frac: 0.8, speed: 30.0) |
| Glacier Stomp | Defense | On Block: Field(field: SlowPlayers, radius: 3.2, seconds: 2.5, strength: 0.6) |
| Singularity Guard | Defense | On Block: Field(field: Attract, radius: 3.5, seconds: 1.2, strength: 40.0) |
| Brace and Load | Defense | On Block: Reload(bullets: 0) |
| Mending Guard | Defense | On Block: Heal(max_hp_frac: 0.12) |
| Ram Guard | Mobility | On Guard: Haste(amount: 0.5, seconds: 1.5) |
| Fast Hands | Utility | Mul(ReloadTime, 0.6) |
| Numbing Rounds | Utility | Mul(FireRate, 0.9); On Hit: Slow(amount: 0.35, seconds: 1.5) |
| Starstruck | Utility | Mul(FireRate, 0.8); On Hit: Freeze(seconds: 0.35) |
| Second Wind | Utility | On Hit: ReduceCooldown(block_frac: 0.25) |
| Handicap | Utility | On RoundStart: Equalize(seconds: 6.0) |
| Pursuit | Mobility | Mul(RunSpeed, 1.25), Mul(MaxHp, 1.1) |
| Bloodrush | Mobility | On Hit: Haste(amount: 0.35, seconds: 2.0) |
| Afterkick | Mobility | On Fire: Recoil(speed: 6.0) |
| Pogo | Mobility | Add(AirJumps, 1.0), Mul(JumpPower, 1.15) |
| Needle Rounds | Projectile | Add(Pierce, 1.0), Mul(BulletSize, 0.8), Mul(BulletSpeed, 1.2) |
| Skewer | Projectile | Add(Pierce, 3.0), Mul(Damage, 0.85), Mul(FireRate, 0.85) |
| Snowballing | Projectile | Add(BulletGrowth, 0.8), Mul(BulletSpeed, 0.8), Mul(Lifetime, 1.3) |
| Late Bloomer | Offense | Add(BulletGrowth, 0.5), Mul(Damage, 0.8) |
| Tiny Target | Mobility | Mul(PlayerSize, 0.7), Mul(MaxHp, 0.85), Mul(RunSpeed, 1.1) |
| Big Boned | Defense | Mul(PlayerSize, 1.4), Mul(MaxHp, 1.6), Mul(RunSpeed, 0.92) |
| Shock Absorber | Defense | Add(DelayedDamage, 0.5) |
| Payment Plan | Defense | Add(DelayedDamage, 0.7), Mul(MaxHp, 0.9); On Hit: Heal(fraction: 0.15) |
| Mending Moss | Defense | Add(Regen, 3.0) |
| Overclocked Heart | Defense | Add(Regen, 7.0), Mul(MaxHp, 0.85) |
| Hop Out | Mobility | On Block: Blink(distance: 5.0) |
| Fold Space | Mobility | Mul(BlockCooldown, 0.85); On Guard: Blink(distance: 8.0) |
| Slip Away | Mobility | On Parry: Blink(distance: 4.0), Cloak(seconds: 1.0) |
| Now You Don't | Utility | On Block: Cloak(seconds: 2.0) |
| Ghost Reload | Utility | On Reload: Cloak(seconds: 1.5) |
| Vanishing Act | Mobility | On Kill: Cloak(seconds: 3.0), Haste(amount: 0.4, seconds: 3.0) |
| Rime Burst | Defense | On Block: FreezeArea(radius: 3.0, seconds: 0.7) |
| Permafrost Shell | Defense | Mul(MaxHp, 1.1); On Hurt: FreezeArea(radius: 2.5, seconds: 0.5) |
| Spare Heart | Defense | Add(Revives, 1.0), Mul(MaxHp, 0.8) |
| Encore | Offense | Add(Revives, 1.0), Mul(MaxHp, 0.7), Mul(Damage, 1.1) |

## Added with mod API 1.7

These 27 cards use the 1.7 primitives: drilling, steered and floor-hugging bullets, seeking bounces, silence, temporary HP,
free blocks, pulls and healing / harmful zones.

| Card | Category | Rarity | Effect |
|---|---|---|---|
| Corner Pocket | Projectile | Uncommon | Add(Bounces, 1.0), Add(BounceSeek, 1.0), Mul(Damage, 0.85) |
| Leaf Blower | Projectile | Common | Mul(Knockback, 2.4), Add(ReloadTime, 0.2) |
| Blood Money | Offense | Rare | Mul(FireRate, 3.0), Add(Ammo, 8.0), Add(FullAuto, 1.0), Mul(Damage, 0.75); On Fire: HurtSelf(hp: 3.0) |
| Woodpecker | Projectile | Rare | Add(Drill, 7.0), Mul(BulletSpeed, 1.1), Add(ReloadTime, 0.25) |
| Backseat Driver | Projectile | Rare | Add(Steer, 5.0), Mul(BulletSpeed, 0.7), Mul(BulletGravity, 0.2), Mul(Lifetime, 1.4) |
| Compound Interest | Projectile | Rare | Add(Bounces, 2.0), Add(BounceDamage, 0.7), Mul(Damage, 0.75), Add(ReloadTime, 0.3) |
| Floor Shark | Projectile | Uncommon | Add(Skim, 1.0), Mul(BulletSpeed, 1.15), Mul(Lifetime, 1.3) |
| Picnic Blanket | Defense | Common | Mul(MaxHp, 1.2), Mul(BlockCooldown, 1.1); On Guard: Field(field: Mend, radius: 2.6, seconds: 3.0, strength: 12.0) |
| Loose Cargo | Defense | Uncommon | Mul(MaxHp, 1.2), Mul(BlockCooldown, 1.1); On Guard: Fuse(delay: 0.5, radius: 1.8, damage: 14.0), Fuse(delay: 0.9, radius: 2.2, damage: 14.0), Fuse(delay: 1.3, radius: 2.6, damage: 14.0) |
| Say It Again | Defense | Uncommon | Mul(MaxHp, 1.2), Mul(BlockCooldown, 1.1); On Guard: AutoBlock(delay: 1.6, seconds: 0.5) |
| Come Here | Defense | Uncommon | Mul(MaxHp, 1.3), Mul(BlockCooldown, 1.1); On Guard: Pull(radius: 9.0, speed: 16.0) |
| Heavy Presence | Defense | Uncommon | Mul(MaxHp, 1.25), Mul(BlockCooldown, 1.15); On Guard: Drain(radius: 3.6, max_hp_frac: 0.2) |
| Battering Ram | Mobility | Uncommon | Mul(BlockCooldown, 1.15); On Guard: Blink(distance: 4.5), Explode(radius: 2.2, damage: 12.0, knockback: 14.0), AutoBlock(delay: 0.4, seconds: 0.4) |
| Shush | Defense | Uncommon | Mul(MaxHp, 1.2), Mul(BlockCooldown, 1.1); On Guard: Silence(radius: 4.5, seconds: 2.0) |
| Bad Carpet | Defense | Uncommon | Mul(BlockCooldown, 1.1); On Guard: Field(field: Harm, radius: 2.6, seconds: 3.0, strength: 14.0), Field(field: SlowPlayers, radius: 2.6, seconds: 3.0, strength: 0.35) |
| Ripsaw Waltz | Defense | Rare | Mul(MaxHp, 1.2), Mul(BlockCooldown, 1.1); On Guard: Field(field: Harm, radius: 2.0, seconds: 3.5, strength: 26.0, follow: true) |
| Dying Star | Defense | Rare | Mul(MaxHp, 1.3), Mul(BlockCooldown, 1.25); On Guard: Pull(radius: 9.0, speed: 18.0), Fuse(delay: 0.7, radius: 3.2, damage: 18.0), Field(field: SlowPlayers, radius: 3.4, seconds: 1.6, strength: 0.7), FreezeArea(radius: 2.4, seconds: 0.5) |
| Second Dinner | Defense | Uncommon | On Hit: Shield(amount: 45.0, seconds: 3.0) |
| Bloodhound Legs | Mobility | Common | Add(ChaseSpeed, 0.45), Mul(MaxHp, 1.1) |
| Finders Keepers | Utility | Uncommon | Add(ReloadTime, 0.4); On Hit: Reload(bullets: 1) |
| Loaded Question | Offense | Rare | Mul(BlockCooldown, 1.1); On Guard: ChargeShot(damage_mul: 1.8, size_mul: 1.5); On Hit: Explode(radius: 1.8, damage: 8.0, knockback: 6.0) |
| Deep Breath | Defense | Rare | Mul(MaxHp, 1.15); On Still: Shield(amount: 40.0, seconds: 1.5), Pull(radius: 9.0, speed: 9.0), Drain(radius: 5.5, damage: 14.0) |
| Cold Company | Defense | Rare | Mul(MaxHp, 1.2); On Pulse: SlowArea(radius: 5.0, amount: 0.35, seconds: 1.1) |
| Uninvited Guest | Defense | Rare | Mul(MaxHp, 1.15); On Pulse: Drain(radius: 5.0, damage: 6.0, heal: 1.0) |
| Sun Lamp | Offense | Rare | Mul(MaxHp, 1.2); On Empty: Drain(radius: 4.0, damage: 8.0); On Reload: Drain(radius: 6.0, damage: 12.0) |
| Last Word | Defense | Rare | Add(ReloadTime, 0.4), Mul(BlockCooldown, 1.15); On Empty: AutoBlock(seconds: 0.9) |
| Mint Condition | Defense | Rare | Add(HealthyArmor, 0.6), Mul(MaxHp, 1.1) |
