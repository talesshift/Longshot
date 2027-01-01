//! The layout of player: Link's flags, his actor's fields and his character controller's.
//!
//! All of these were known to the host before the player service: hos_main.c's Link update and the control bridge's
//! samples read the same flags and offsets.

use crate::mem::Field;

/// `Player_Rot_For_Map` (Float): Link's facing on the map, in degrees (pointing the other way round from his own).
pub const FLAG_PLAYER_ROT: u32 = 0xa4ae_e8cd;
/// `PlayerStatus.Life` (Int): his life, in quarter hearts.
pub const FLAG_LIFE: u32 = 0x31ab_5580;
/// `PlayerStatus.MaxLife` (Int): his most life, in quarter hearts.
pub const FLAG_MAX_LIFE: u32 = 0xfbe0_1da1;
/// `PlayerStatus.CurrentRupee` (Int): his rupees.
pub const FLAG_RUPEES: u32 = 0xa779_21d7;
/// The Int flag the pouch's caps' struct names for its member Rupee: the wallet's size, what `QueryIsRupeeMax`
/// (f_80a876a0) compares the rupees with.
pub const FLAG_MAX_RUPEES: u32 = 0xe001_0a50;

/// An actor's first word: its class's vtable (Link's is `Location::actors_vtable`).
pub const ACTOR_VTABLE: Field<u64> = Field::new(0);
/// Link's actor's components (a pointer).
pub const COMPONENTS: Field<u64> = Field::new(624);
/// In his components: his movement (a pointer).
pub const COMPONENTS_MOVEMENT: Field<u64> = Field::new(800);
/// In his components: his player object (a pointer).
pub const COMPONENTS_PLAYER: Field<u64> = Field::new(0x358);
/// In his player object: the code of the item on ZR (`crate::triggers`).
pub const ZR_ITEM: Field<u32> = Field::new(0x7d0);
/// In his player object: his actor (how his player object is told from another's or a freed one).
pub const PLAYER_ACTOR: Field<u64> = Field::new(24);
/// In his player object: the y of the point his fall is measured from (the point at +0x18d0, three floats): his
/// position while he stands (f_8061cea0 copies it in), the top of his jump in the air. His life component's air peak
/// ([`AIR_PEAK_Y`]) is made from it each frame, so a reset sets both. Build e0f3ccfa.
pub const FALL_START_Y: Field<f32> = Field::new(0x18d4);
/// In his player object: the same y again (f_8061cea0 sets it with the point), which the reset sets too.
pub const FALL_START_Y2: Field<f32> = Field::new(0x18ec);
/// In his player object: where the left stick's yaw is, radians on the ground (0 toward +z, a quarter turn toward +x:
/// the camera's turn is in it), a pointer to the float. Build e0f3ccfa, as the four below.
pub const STICK_YAW: Field<u64> = Field::new(144);
/// In his player object: where the left stick's tilt is (0 released to 1), a pointer to the float.
pub const STICK_TILT: Field<u64> = Field::new(160);
/// The tilt above which his roll takes the stick as pushed (f_80953470).
pub const STICK_PUSHED: f32 = 0.05;
/// In his roll's record (ExecutePlayerRolling): whether he was locked on as it began, a byte: it then takes no heading
/// of the stick's (f_80950710).
pub const ROLL_LOCKED: Field<u8> = Field::new(33);
/// In his player object: the slots of his animation controller his body's layers are in (upper and lower body, right
/// and left arm), an i32 each. A roll moves him by the lower body's animation (f_80953e80 reads its root's motion).
pub const BODY_LAYERS: [Field<i32>; 4] = [Field::new(4060), Field::new(4064), Field::new(4068), Field::new(4072)];
/// In his movement: his actor again (how a live Link is told from a freed one).
pub const MOVEMENT_ACTOR: Field<u64> = Field::new(24);
/// In his components: his life component (a pointer; also `layout::actors::LIFE_COMPONENT`).
pub const COMPONENTS_LIFE: Field<u64> = Field::new(0x2b8);
/// In his life component: its internal damage calculator's actor (the calculator at +0x1338, its actor at +8): him
/// again, how his air peak is told from another actor's or a freed one's.
pub const AIR_PEAK_ACTOR: Field<u64> = Field::new(0x1340);
/// In his life component: the highest y he reached since he last stood on the ground, metres, the game's axes (the
/// internal damage calculator's +0x560). His update (f_804a49e0 for the life component, f_804a3ed0 for the
/// calculator) sets it to his y while he stands and to the greater of it and his y while he is in the air, and keeps
/// how far below it he is at +0x189c, the distance his fall damage (f_804a2740, the site rules.fall's function) is
/// measured with. Build e0f3ccfa.
pub const AIR_PEAK_Y: Field<f32> = Field::new(0x1898);
/// Link's position in his actor: three floats, metres, the game's axes (hos_main.c's actor + 796).
pub const POS_AT: u64 = 0x31c;
/// In the attention system (the object `Location::player_attention` holds): the actor link (`layout::actors`'
/// `LINK_*`) of the actor Link is locked on to, its id `u32::MAX` while he is locked on to none. An attention sender is
/// locked on when this link names its actor: QueryAttentionSenderGetCheckIsLockedOn (f_80b52560) tests the id for
/// `u32::MAX`, then the link as `crate::actors::link_actor` does, then compares the id with its own actor's. Build
/// e0f3ccfa.
pub const ATTENTION_LOCK_ON: u64 = 0xb68;

/// In his components: his attention component (a pointer), the one f_80992d40 answers for an actor, of the class
/// `Location::player_attentionClass` names. It keeps the candidates he may lock on to and the time lock-on stays
/// invalid; the BT action OneShotSetTimerInvalidAttentionLockOn (f_8295dea0) empties the one
/// (`Location::player_attentionClear`) and sets the other. Build e0f3ccfa.
pub const COMPONENTS_ATTENTION: Field<u64> = Field::new(0x158);
/// In his attention component: its actor (him), as f_82de5df0 reads it.
pub const ATTENTION_ACTOR: Field<u64> = Field::new(0x18);
/// In his attention component: how many candidates its list holds (the clear sets it to 0, under the list's mutex).
pub const ATTENTION_CANDIDATES: Field<i32> = Field::new(0x78);
/// In his attention component: the candidates, an array of [`ATTENTION_CANDIDATES`] node pointers. Each node's first
/// word is its candidate's record, whose [`CANDIDATE_ACTOR`] is the actor. The attention system's update (f_8022ffc0)
/// locks on to the first node's actor, read under the list's mutex (+0x98).
pub const ATTENTION_NODES: Field<u64> = Field::new(0x80);
/// In his attention component: total raw detected candidates populated by `f_807a9600` / sorted by `f_807ad400`,
/// before `f_80608d00` truncates `ATTENTION_NODES` while locked on. Build e0f3ccfa.
pub const ATTENTION_RAW_CANDIDATES: Field<i32> = Field::new(0x28);
/// In his attention component: raw candidate node array (`[comp, +0x30]`), partitioned by type via [`ATTENTION_TYPE_STARTS_AT`].
pub const ATTENTION_RAW_NODES: Field<u64> = Field::new(0x30);
/// In his attention component: 11 × i32 start indices into [`ATTENTION_RAW_NODES`] (slot 1 at `+0x3c` is `LockOn`, `-1` empty).
pub const ATTENTION_TYPE_STARTS_AT: u64 = 0x38;
/// Number of attention type buckets in [`ATTENTION_TYPE_STARTS_AT`].
pub const ATTENTION_TYPE_COUNT: usize = 11;
/// In his attention component: priority actor id read by `f_80609ac0` when `mode == 2` (`ForcePriorityActor`, flag bit `0x20` at `+0x1bc`).
pub const ATTENTION_FORCE_ACTOR_ID: Field<u32> = Field::new(0x1b8);
/// In an actor: its numeric id (`[actor, #0x18]`), matched against [`ATTENTION_FORCE_ACTOR_ID`] in `f_80609ac0`.
pub const ACTOR_ID: Field<u32> = Field::new(0x18);
/// In a candidate node: its record (a pointer).
pub const NODE_RECORD: Field<u64> = Field::new(0);
/// In a candidate's record: its actor (a pointer), the one f_8022ffc0 sets the lock-on link to.
pub const CANDIDATE_ACTOR: Field<u64> = Field::new(0x8);
/// The most candidates [`crate::player::site_pick`] looks through (the game's lists hold a few).
pub const CANDIDATES_MAX: i32 = 64;
/// `player.attentionScore` (f_807a9200 + 0x138): register holding the receiver actor being scored for candidate order.
pub const ATTENTION_SCORE_RECEIVER_REG: usize = 19;
/// `player.attentionScoreWeight` (`f_807a9200 + 0x1a8`): register holding the candidate's `NODE_RECORD` (`x21`).
pub const ATTENTION_SCORE_RECORD_REG: usize = 21;
/// `player.attentionScoreWeight` (f_807a9200 + 0x1a8): register holding native angleFactor (`s0`).
pub const ATTENTION_SCORE_ANGLE_VREG: usize = 0;
/// `player.attentionScoreWeight` (f_807a9200 + 0x1a8): register holding native distFactor (`s8`).
pub const ATTENTION_SCORE_DIST_VREG: usize = 8;
/// `player.attentionScoreWeight` (`f_807a9200 + 0x1a8`): callee-saved horizontal delta x (`s11`, metres).
pub const ATTENTION_SCORE_DX_VREG: usize = 11;
/// `player.attentionScoreWeight` (`f_807a9200 + 0x1a8`): callee-saved horizontal delta z (`s9`, metres).
pub const ATTENTION_SCORE_DZ_VREG: usize = 9;
/// `player.attentionScoreWeight` (`f_807a9200 + 0x1a8`): callee-saved additive priority bonus (`s15`) used in `fadd s3, s1, s15`.
pub const ATTENTION_SCORE_BONUS_VREG: usize = 15;
/// In a candidate's record (`x21`): u32 attention type (`1` = LockOn, vs `(A)` Talk/Check/Grab or AutoAim).
pub const NODE_RECORD_ATTENTION_TYPE: Field<u32> = Field::new(48);
/// Native `AttentionType` value indicating Z-Target Lock-On (`f_807a9200` checks `ldr w8, [x21, #48]; cmp w8, #1`).
pub const ATTENTION_TYPE_LOCK_ON: u32 = 1;
/// `player.attentionScoreWeight` (`f_807a9200 + 0x1a8`): per-actor minimum priority band (`s1`, loaded at `+0x44`).
pub const ATTENTION_SCORE_MIN_PRIO_VREG: usize = 1;
/// `player.attentionScoreWeight` (`f_807a9200 + 0x1a8`): per-actor maximum priority band (`s2`, loaded at `+0x48`).
pub const ATTENTION_SCORE_MAX_PRIO_VREG: usize = 2;
/// In an attention client (`x26`): byte flag `1` marking receiver-owned cones (Link's Z-target/Navi cone).
pub const ATTENTION_CLIENT_RECEIVER_OWNED: Field<u8> = Field::new(16);
/// `player.attentionRange` / `player.attentionRangeOther`: register holding receiver actor (`x24`).
pub const ATTENTION_RANGE_RECEIVER_REG: usize = 24;
/// `player.attentionRange` / `player.attentionRangeOther`: register holding attention client (`x26`).
pub const ATTENTION_RANGE_CLIENT_REG: usize = 26;
/// `player.attentionRange` / `player.attentionRangeOther`: float register holding effective radius (`s0`).
pub const ATTENTION_RANGE_VREG: usize = 0;
/// `player.attentionRange` (`f_807a9600 + 0xe90`): register holding candidate `NODE_RECORD` (`x21`).
pub const ATTENTION_RANGE_RECORD_REG: usize = 21;
/// `player.attentionRangeOther` (`f_807a9600 + 0x1e8c`): register holding candidate `NODE_RECORD` (`x23`).
pub const ATTENTION_RANGE_OTHER_RECORD_REG: usize = 23;
/// `player.attentionLockOnSwitch` (`f_80608d00 + 0x22c`): register holding attention component (`x19`).
pub const ATTENTION_SWITCH_COMPONENT_REG: usize = 19;
/// `player.attentionLockOnSwitch` (`f_80608d00 + 0x22c`): register holding list update mode (`w8`, `2` = ForcePriorityActor rebuild).
pub const ATTENTION_SWITCH_MODE_REG: usize = 8;
/// `player.attentionLockOnSwitch` (`f_80608d00 + 0x22c`): register holding pointer to forced actor id (`x22`).
pub const ATTENTION_SWITCH_PRIORITY_PTR_REG: usize = 22;
/// `player.attentionBroadRange` (`f_807a9600 + 0x1fe8`): register holding attention component (`x24`).
pub const ATTENTION_BROAD_RANGE_COMPONENT_REG: usize = 24;
/// `player.attentionBroadRange` (`f_807a9600 + 0x1fe8`): float register holding squared range (`s1`).
pub const ATTENTION_BROAD_RANGE_SQ_VREG: usize = 1;
/// `player.attentionCone` / `player.attentionConeOther`: register holding receiver actor (`x24`).
pub const ATTENTION_CONE_RECEIVER_REG: usize = 24;
/// `player.attentionCone` / `player.attentionConeOther`: register holding attention client (`x26`).
pub const ATTENTION_CONE_CLIENT_REG: usize = 26;
/// `player.attentionCone` / `player.attentionConeOther`: float register holding cone half-angle in degrees (`s10`).
pub const ATTENTION_CONE_DEG_VREG: usize = 10;
/// `player.attentionScreen` / `player.attentionScreenOther`: register holding receiver actor (`x24`).
pub const ATTENTION_SCREEN_RECEIVER_REG: usize = 24;
/// `player.attentionScreen` / `player.attentionScreenOther`: float register holding frustum margin radius (`s1`).
pub const ATTENTION_SCREEN_MARGIN_VREG: usize = 1;
/// In his attention component: the seconds lock-on stays invalid. While it is above about 1e-7, f_82de63f0 (its
/// class's slot 0x88) does not put the component among the attention system's active receivers. The BT action sets
/// it, and [`ATTENTION_INVALID_SET`], to its seconds, and [`ATTENTION_INVALID_END`] to -1.
pub const ATTENTION_INVALID: Field<f32> = Field::new(0x180);
/// In his attention component: the seconds the BT action set the timer to.
pub const ATTENTION_INVALID_SET: Field<f32> = Field::new(0x184);
/// In his attention component: the float the BT action sets to -1 with the timer.
pub const ATTENTION_INVALID_END: Field<f32> = Field::new(0x188);

/// Navi, as QueryNaviGetAttentionActorLink (f_82a8c810) and QueryNaviAttentionType (f_82a8b6e0) find her through
/// f_80ccf800: the object `Location::player_naviOwner` holds, its +0x1f0 a parts table whose count (`NAVI_PARTS_COUNT`)
/// is above `NAVI_PART` and whose array (`NAVI_PARTS`) holds her part at `NAVI_PART`, of the class whose vtable's slot
/// 0 is `Location::player_naviClass`. Build e0f3ccfa.
pub const NAVI_OWNER_PARTS: Field<u64> = Field::new(0x1f0);
/// The parts table's count.
pub const NAVI_PARTS_COUNT: Field<u32> = Field::new(0x50);
/// The parts table's array of part pointers.
pub const NAVI_PARTS: Field<u64> = Field::new(0x58);
/// Navi's index in it.
pub const NAVI_PART: u64 = 34;
/// In Navi's part: the actor link (`layout::actors`' `LINK_*`) of the actor she attends to now (flies to, and the
/// target button would lock on to), its id `u32::MAX` while none. Seen in a run (2026-12-08): set on Kokiri, Saria
/// and a sign as Link came near, without the button, and emptied as he went away; the lock-on took the same actor.
pub const NAVI_ATTENTION: u64 = 0xa68;
/// In Navi's part: her mode; while it is `NAVI_MODE_ATTEND`, QueryNaviAttentionType answers `NAVI_KIND`, otherwise
/// the mode itself.
pub const NAVI_MODE: Field<u32> = Field::new(0x1084);
/// The mode in which the kind is `NAVI_KIND`: the one seen in play. A run also saw 0 in a short cutscene, with her
/// link still naming the actor, so the kind read 0 then.
pub const NAVI_MODE_ATTEND: u32 = 4;
/// In Navi's part: the kind of what she attends to (seen: 0 none, 1 a Kokiri or Saria, 2 a sign, 3 an enemy: Peahat
/// larvae).
pub const NAVI_KIND: Field<u32> = Field::new(0xb48);

/// From his components to his character controller: the pointers followed in turn (+0x50, +0x20, +0x10, +0x08), as
/// `game_actor_controller` finds it.
pub const CCT_CHAIN: [Field<u64>; 4] = [Field::new(0x50), Field::new(0x20), Field::new(0x10), Field::new(0x08)];
/// The controller's first word: its class's vtable.
pub const CCT_VTABLE: Field<u64> = Field::new(0);
/// In the controller's class (its vtable): the game's ChangePosition, which tells a character controller
/// (`Location::actors_cctChangePosition`).
pub const CCT_METHOD: Field<u64> = Field::new(0xe8);
/// In the controller: its physics body (a pointer).
pub const CCT_BODY: Field<u64> = Field::new(0x20);
/// In the body: its linear velocity, three floats in metres a second (what the controller's +0x120,
/// `QueryPhysicsCctGetLinearVelocity`'s getter f_838b3f40, reads).
pub const BODY_VELOCITY_AT: u64 = 0xe0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_life_flag_is_its_names_hash() {
        assert_eq!(crate::flags::hash(b"PlayerStatus.Life"), FLAG_LIFE);
    }
}
