//! The engine's own callbacks at the game's hook sites, installed at start: every site of the tables whose row
//! names an engine callback (`engine`) and that belongs to the core.
//!
//! Each callback lives beside its feature (the high-fps fixes in [`crate::fixes::high_fps`], the barriers in
//! [`crate::fixes::barrier`], the opening skip in [`crate::session`] ...); this module only lists them, and holds the
//! few that sit over a host feature (the mouse look, the zstd decodes, the upscalers' jitter):
//! those read their site's registers here and hand them to the host's C through `host-sys`. The button prompts' three
//! (`text.boxDraw`, `text.boxLayout`, `font.glyphRender`) read theirs here and run in [`crate::prompts`]. The rendering
//! sites' (Native HDR's scene format, the dynamic resolution, the fixed scale) are [`crate::render`]'s.
//!
//! Outcome sites (a branch, allow, jump, replace or can-return site on a worker thread) can only be
//! set at start: nothing is set there at run time. A built-in mod's outcome site (Voice language's
//! `options.voiceWritten`, Camera centering's `camera.followYaw`, each in its mod's `sites.toml`) has its engine
//! callback in the mod's crate, installed by `longshot-game` at start right after these ([`MOD_OUTCOME_SITES`] lists
//! them). The shared pause renderer uses the same startup path even when Widescreen is off.
//! The system mods' other sites (text speed, Damage taken, sprint, widescreen, Skip title, shadows) are not
//! installed here: each mod handles its own through
//! the API. `camera.lens` is the core's: its callback applies the mods' field-of-view factors (`longshot/camera`'s
//! `setFovScale`, the Field of view mod's setting among them) and serves the mods' cameras.

use game_sites::{Handler, SiteCx, SiteId, chain};
use guest::GuestCtx;

use crate::layout::engine as layout;

/// One engine callback: its site's name and what runs there.
#[derive(Debug, Clone)]
pub struct EngineCallback {
    /// The site, by its name in the site tables.
    pub site: &'static str,
    /// What runs there.
    pub handler: Handler,
}

const fn rust(site: &'static str, f: game_sites::SiteFn) -> EngineCallback {
    EngineCallback { site, handler: Handler::Fn(f) }
}

/// What the core calls out to, beside its sites: handed in whole at [`install`], so none can be left unset (a field
/// forgotten does not compile, where a setter nothing called left the save moments unheard).
#[derive(Clone, Copy)]
pub struct Wiring {
    /// Told of each save request the save trace lets through (the script mods' storage and undo journal). Any
    /// thread; cheap.
    pub save_request: fn(),
    /// Told when the power menu's request is withdrawn before any write: what was kept for it must not go to another
    /// save. Any thread; cheap.
    pub save_withdrawn: fn(),
}

/// Installs every core engine callback whose site this build has (a site of another build's tables is skipped: the
/// lift places only this build's), with what the core calls out to. Called once at start, before the game's first
/// frame.
pub fn install(wiring: Wiring) {
    crate::session::wire(wiring);
    for cb in callbacks() {
        if let Some(site) = SiteId::by_name(cb.site) {
            chain::install_engine(site, cb.handler);
        }
    }
    crate::narration::install();
    crate::title_menu::install();
}

/// The core's engine callbacks: the host's features first, then the game's features by module.
#[must_use]
pub fn callbacks() -> Vec<EngineCallback> {
    let mut v = vec![
        // ---- the host's features on sites (this module) ----
        rust("items.equipmentCard", crate::gear::cards::on_confirm),
        rust("items.shortcutConfirm", crate::equipment::shortcut_confirm),
        rust("items.nativeSelected", crate::equipment::native_selected),
        rust("items.quickSelectFilter", crate::quick_select::filter_entry),
        rust("items.quickSelectGroupedFilter", crate::quick_select::filter_entry),
        rust("items.quickSelectKeepHiddenAssignment", crate::quick_select::keep_hidden_assignment),
        rust("magic.fullHighlight", crate::magic::full_highlight),
        rust("items.usableVisual", crate::equipment::usable_visual),
        rust("items.usableCount", crate::equipment::usable_count),
        rust("items.usableStock", crate::equipment::usable_stock),
        rust("items.usableSelected", crate::equipment::usable_selected),
        rust("items.inventoryCurrent", crate::equipment::inventory_current),
        rust("items.inventorySelected", crate::equipment::inventory_selected),
        rust("items.inventorySelectedFrame", crate::equipment::inventory_selected_frame),
        rust("items.pouchTableLoaded", crate::pouch_rows::table_loaded),
        rust("items.pouchTableJoined", crate::pouch_rows::table_loaded),
        rust("items.inventoryHeld", crate::pouch_rows::inventory_held),
        rust("items.inventoryBind", crate::equipment::inventory_bind),
        rust("items.inventoryRefreshRow", crate::equipment::inventory_refresh_row),
        rust("items.inventoryUpdateWidget", crate::equipment::inventory_missing_update),
        rust("items.inventoryFocusWidget", crate::equipment::inventory_missing_focus),
        rust("items.inventoryButtonWidget", crate::equipment::inventory_missing_widget),
        rust("items.inventoryIconWidget", crate::equipment::inventory_missing_widget),
        rust("items.shortcutOrder", crate::equipment::shortcut_order),
        rust("items.inventoryOpenWidget", crate::equipment::inventory_missing_widget),
        rust("items.inventoryCloseWidget", crate::equipment::inventory_missing_widget),
        rust("items.inventoryFrameWidget", crate::equipment::inventory_missing_widget),
        rust("items.inventoryCursorWidget", crate::equipment::inventory_missing_cursor),
        rust("items.inventoryEquipWidget", crate::equipment::inventory_missing_equip),
        rust("items.inventoryEquipRefresh", crate::equipment::inventory_missing_equip),
        rust("items.customFocusCurrent", crate::equipment::custom_focus_current),
        rust("items.customFocusMatch", crate::equipment::custom_focus_match),
        rust("items.customHudTick", crate::equipment::custom_hud_tick),
        rust("items.customHudCurrent", crate::equipment::custom_hud_current),
        rust("items.customHudName", crate::equipment::custom_hud_name),
        EngineCallback { site: "camera.gyroStick", handler: Handler::C(host_sys::sites::gyro_stick()) },
        EngineCallback { site: "camera.gyroActivity", handler: Handler::C(host_sys::sites::gyro_activity()) },
        rust("camera.update", on_camera_update),
        rust("pauseButtons.layout", crate::pause_buttons::on_layout),
        rust("pauseButtons.screen", crate::pause_buttons::on_screen),
        rust("pauseButtons.page", crate::pause_buttons::on_page),
        rust("pauseButtons.state", crate::pause_buttons::on_state),
        rust("pauseButtons.gone", crate::pause_buttons::on_gone),
        // (the native mouse in the player camera's other nodes: the aim, the turned cameras, the locked-on aim,
        // Z-targeting; crate::camera::mouse's nodes)
        rust("camera.aim", on_camera_aim),
        rust("camera.aimed", on_camera_aimed),
        rust("camera.turnYaw", on_camera_turn_yaw),
        rust("camera.turnPitch", on_camera_turn_pitch),
        rust("camera.lockOnAim", on_camera_lock_on_aim),
        rust("camera.lockOn", on_camera_lock_on),
        rust("camera.lockOnYaw", on_camera_lock_on_yaw),
        rust("camera.lockOnPitch", on_camera_lock_on_pitch),
        rust("text.boxDraw", on_text_box_draw),
        rust("text.boxLayout", on_text_box_layout),
        rust("font.glyphRender", on_font_glyph_render),
        // (more effects than the game's 512 when a mod asks: list and links once, at the start; listStart one load a
        // frame; listFull past entry 511: never without a raise, and for each effect listed with one)
        rust("particles.list", crate::particles::on_list),
        rust("particles.listStart", crate::particles::on_list_start),
        rust("particles.listFull", crate::particles::on_list_full),
        rust("particles.links", crate::particles::on_links),
        // (each block of an ended effect: a compare, and only past the 4,096 the game's list holds more)
        rust("particles.ended", crate::particles::on_ended),
        EngineCallback { site: "zstd.stream", handler: Handler::C(host_sys::sites::zstd_stream()) },
        EngineCallback { site: "zstd.frames", handler: Handler::C(host_sys::sites::zstd_frames()) },
        // (the gameplay angle scaled by the mods' field-of-view factors; the mods' cameras' field of view)
        rust("camera.lens", on_camera_lens),
        // (heart protection, the Debug tab's, whichever mod set it: the Damage taken mod's handler scales before it)
        rust("actors.animPlay", crate::anim::on_play),
        rust("player.lifeHit", on_life_hit),
        rust("player.lifeWrite", on_life_write),
        rust("jitter.viewRows", on_jitter_view_rows),
        rust("jitter.viewRowX", on_jitter_view_row_x),
        rust("jitter.viewRowY", on_jitter_view_row_y),
        rust("foliage.impostorFlags", on_foliage_impostor_flags),
        rust("pool.descFlags", on_pool_desc_flags),
        rust("pool.eventFlags", on_pool_event_flags),
    ];
    v.extend(features());
    v
}

/// The callbacks that live beside the game's features, from each feature's module.
fn features() -> Vec<EngineCallback> {
    use crate::{debug, session, video};
    let mut v: Vec<EngineCallback> = vec![
        // ---- the opening skip, the save trace (crate::session) ----
        rust("opening.request", session::on_opening_request),
        rust("opening.timeline", session::on_opening_timeline),
        rust("opening.skipQuery", session::on_opening_skip_query),
        rust("event.skip", session::on_event_skip),
        rust("save.request", session::on_save_request),
        rust("save.sideRequest", on_save_native_request),
        rust("save.managerRequest", on_save_native_request),
        rust("save.otherRequest", on_save_native_request),
        rust("save.pauseWaitEarly", on_save_pause_wait_early),
        rust("save.readinessWait", on_save_pause_allow),
        rust("save.autoPauseWait", on_save_auto_pause_allow),
        rust("save.pauseWaitLate", on_save_pause_wait_late),
        rust("save.pauseRelease", on_save_pause_release),
        // ---- the game's dungeon adds a dungeon's item by Longshot's name holds (crate::rewards) ----
        rust("rewards.dungeonSmallKey", crate::rewards::on_dungeon_small_key),
        rust("rewards.dungeonMap", crate::rewards::on_dungeon_map),
        rust("rewards.dungeonCompass", crate::rewards::on_dungeon_compass),
        rust("rewards.dungeonBossKey", crate::rewards::on_dungeon_boss_key),
        // ---- the camera's turn speed, the movie frames, whole frames, the ocarina's wait, loops (crate::video) ----
        rust("camera.yawSpeed", video::on_camera_yaw_speed),
        rust("camera.pitchSpeed", video::on_camera_pitch_speed),
        rust("camera.yawSpeedLevel2", video::on_camera_yaw_speed_level2),
        rust("camera.pitchSpeedLevel2", video::on_camera_pitch_speed_level2),
        rust("movie.frameCount", video::on_movie_frame_count),
        rust("frame.wholePickup", video::on_frame_whole_pickup),
        rust("frame.wholeWater", video::on_frame_whole_water),
        rust("frame.wholeTimeOfDay", video::on_frame_whole_time_of_day),
        rust("frame.wholeScarecrowPlay", video::on_frame_whole_scarecrow_play),
        rust("frame.wholeScarecrowRecord", video::on_frame_whole_scarecrow_record),
        rust("frame.wholeScarecrowLast", video::on_frame_whole_scarecrow_last),
        rust("frame.wholeFloorWeb", video::on_frame_whole_floor_web),
        rust("ocarina.waitStart", video::on_ocarina_wait_start),
        rust("ocarina.waitTick", video::on_ocarina_wait_tick),
        rust("ocarina.waitMode", video::on_ocarina_wait_mode),
        rust("ocarina.waitContext", video::on_ocarina_wait_context),
        rust("ocarina.waitOwner", video::on_ocarina_wait_owner),
        rust("ocarina.waitDone", video::on_ocarina_wait_done),
        rust("ocarina.waitReset", video::on_ocarina_wait_reset),
        rust("rules.grappleBounce", crate::grapple::on_bounce),
        rust("rules.grappleReach", crate::grapple::reach::on_reach),
        rust("rules.grappleLaunch", crate::grapple::reach::on_launch),
        rust("rules.grappleHold", crate::grapple::reach::on_hold),
        rust("ocarina.melody", crate::ocarina::on_ocarina_melody),
        rust("ocarina.songbookPreview", crate::songbook::on_preview),
        rust("anim.loopStep", video::on_anim_loop_step),
        rust("anim.loopStepOther", video::on_anim_loop_step_other),
        rust("anim.loopPose", video::on_anim_loop_pose),
        // ---- Link's update, flight, the free camera, Movement speed (crate::debug) ----
        rust("player.update", debug::on_player_update),
        rust("player.attentionScoreWeight", crate::player::on_attention_score_weight),
        rust("player.attentionRange", crate::player::on_attention_range),
        rust("player.attentionRangeOther", crate::player::on_attention_range_other),
        rust("player.attentionBroadRange", crate::player::on_attention_broad_range),
        rust("player.attentionCone", crate::player::on_attention_cone),
        rust("player.attentionConeOther", crate::player::on_attention_cone),
        rust("player.attentionScreen", crate::player::on_attention_screen),
        rust("player.attentionScreenOther", crate::player::on_attention_screen),
        rust("player.attentionLockOnSwitch", crate::player::on_attention_lock_on_switch),
        rust("player.pose", debug::on_player_pose),
        rust("player.flightRotation", debug::on_player_flight_rotation),
        rust("camera.view", debug::on_camera_view),
        rust("player.speedMove", debug::on_player_speed_move),
        rust("player.speedMoveOther", debug::on_player_speed_move_other),
        rust("player.speedSet", debug::on_player_speed_set),
        rust("player.speedSetComponent", debug::on_player_speed_set_component),
        // ---- the present and the output preview's window swap: the host's C, which keeps their state ----
        EngineCallback { site: "present.eventPoll", handler: Handler::C(host_sys::sites::present_event_poll()) },
        EngineCallback { site: "present.eventPollLoop", handler: Handler::C(host_sys::sites::present_event_poll()) },
        EngineCallback { site: "frame.limiterWait", handler: Handler::C(host_sys::sites::frame_limiter_wait()) },
        EngineCallback { site: "shadow.characterSide", handler: Handler::C(host_sys::sites::shadow_character_side()) },
        EngineCallback { site: "present.pollSleep", handler: Handler::C(host_sys::sites::present_poll_sleep()) },
        EngineCallback { site: "present.queueWait", handler: Handler::C(host_sys::sites::present_queue_wait()) },
        EngineCallback { site: "present.preAcquire", handler: Handler::C(host_sys::sites::present_pre_acquire()) },
        EngineCallback { site: "present.windowMade", handler: Handler::C(host_sys::sites::present_window_made()) },
        // ---- the output size: the native output's deferred rebuild, the host's C (its state is nvn_native.c's) ----
        EngineCallback {
            site: "output.nativeRebuild",
            handler: Handler::C(host_sys::sites::defer_native_output_rebuild()),
        },
    ];
    // ---- the core fixes and the menus' mouse: each module's own list ----
    for list in [
        crate::fixes::high_fps::ENGINE_CALLBACKS,
        crate::fixes::barrier::ENGINE_CALLBACKS,
        crate::fixes::heap_retry::ENGINE_CALLBACKS,
        crate::fixes::tex_compact::ENGINE_CALLBACKS,
        crate::fixes::ocb_hold::ENGINE_CALLBACKS,
        crate::fixes::box_light::ENGINE_CALLBACKS,
        crate::fixes::owned_horse::ENGINE_CALLBACKS,
        crate::fixes::text_flags::ENGINE_CALLBACKS,
        crate::fixes::screens_pool::ENGINE_CALLBACKS,
        crate::cast::ENGINE_CALLBACKS,
        crate::menus::ENGINE_CALLBACKS,
        crate::layouts::ENGINE_CALLBACKS,
        crate::action_prompt::ENGINE_CALLBACKS,
        crate::in_play::ENGINE_CALLBACKS,
        crate::roll::ENGINE_CALLBACKS,
        crate::render::ENGINE_CALLBACKS,
        crate::output::ENGINE_CALLBACKS,
        crate::map::ENGINE_CALLBACKS,
    ] {
        v.extend(list.iter().map(|&(site, f)| rust(site, f)));
    }
    // ---- the Havok cloth on host kernels (HOS_NATIVE_CLOTH: none when it is 0; check mode's compares with it) ----
    v.extend(cloth::callbacks().into_iter().map(|(site, f)| rust(site, f)));
    // ---- the software occlusion rasterizer on host code (HOS_NATIVE_OCC_RASTER: none when it is 0) ----
    v.extend(occ_raster::callbacks().into_iter().map(|(site, f)| rust(site, f)));
    v
}

// ---- the host's features ----

fn on_save_native_request(cx: &mut SiteCx<'_, '_>) -> i32 {
    crate::save_now::requested();
    cx.next()
}

fn on_save_pause_wait_early(cx: &mut SiteCx<'_, '_>) -> i32 {
    i32::from(crate::save_now::pause_wait(cx.guest().x(19), false))
}

fn on_save_pause_wait_late(cx: &mut SiteCx<'_, '_>) -> i32 {
    i32::from(crate::save_now::pause_wait(cx.guest().x(19), true))
}

fn on_save_pause_allow(cx: &mut SiteCx<'_, '_>) -> i32 {
    i32::from(!crate::save_now::pause_allow(cx.guest().x(19), true))
}

fn on_save_auto_pause_allow(cx: &mut SiteCx<'_, '_>) -> i32 {
    i32::from(!crate::save_now::pause_allow(cx.guest().x(19), false))
}

fn on_save_pause_release(cx: &mut SiteCx<'_, '_>) -> i32 {
    crate::save_now::pause_release(cx.guest().w(0));
    0
}

/// `camera.update` (entry): the player camera, before its update reads anything, to a mod's camera rig that drives
/// the player's facing (its yaw set to the view's), else to the native mouse look. One of the two turns it, never
/// both.
fn on_camera_update(cx: &mut SiteCx<'_, '_>) -> i32 {
    let camera = cx.guest().x(layout::MOUSE_CAMERA_REG);
    crate::camera::move_dir::player_camera(camera);
    if !crate::camera::facing_hook(camera) {
        crate::camera::mouse::update(camera);
    }
    0
}

/// `vreg`, an s register, plus `by`, written as the lift writes an s register (the rest of the vector zeroed); the
/// register as the game left it for exactly 0.
fn add_s(g: &mut GuestCtx<'_>, vreg: usize, by: f32) {
    if by != 0.0 {
        let t = g.vreg_f32(vreg) + by;
        g.set_vreg_f32(vreg, t);
    }
}

/// `camera.aim` (entry): the aiming node, before its update reads its angles.
fn on_camera_aim(cx: &mut SiteCx<'_, '_>) -> i32 {
    crate::camera::mouse::aim(cx.guest().x(layout::MOUSE_NODE_REG));
    0
}

/// `camera.aimed` (before the view's direction is made of them): the aim's angles of this update, the pitch at +4 and the
/// yaw at +8 of what x0 points at, after the stick, the gyroscope and the limits.
fn on_camera_aimed(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let (node, angles) = (g.x(layout::MOUSE_AIMED_NODE_REG), g.x(layout::MOUSE_AIMED_ANGLES_REG));
    if let (Some(pitch), Some(yaw)) = (crate::mem::read::<f32>(angles, 4), crate::mem::read::<f32>(angles, 8)) {
        crate::camera::mouse::aimed(node, pitch, yaw);
    }
    0
}

/// `camera.turnYaw` (return): s0, the stick's yaw turn of this frame, plus the mouse's.
fn on_camera_turn_yaw(cx: &mut SiteCx<'_, '_>) -> i32 {
    add_s(cx.guest(), layout::MOUSE_TURN_VREG, crate::camera::mouse::node_turn(0));
    0
}

/// `camera.turnPitch` (return): s0, the stick's pitch turn of this frame, plus the mouse's.
fn on_camera_turn_pitch(cx: &mut SiteCx<'_, '_>) -> i32 {
    add_s(cx.guest(), layout::MOUSE_TURN_VREG, crate::camera::mouse::node_turn(1));
    0
}

/// `camera.lockOnAim` (entry): the locked-on aim's node, before it turns its offsets by the stick.
fn on_camera_lock_on_aim(cx: &mut SiteCx<'_, '_>) -> i32 {
    crate::camera::mouse::lock_aim(cx.guest().x(layout::MOUSE_NODE_REG));
    0
}

/// `camera.lockOn` (entry): Z-targeting's node, before its update.
fn on_camera_lock_on(cx: &mut SiteCx<'_, '_>) -> i32 {
    crate::camera::mouse::lock_on_seen(cx.guest().x(layout::MOUSE_NODE_REG));
    0
}

/// `camera.lockOnYaw` (before the yaw paths' join): the mouse's degrees went into the node's yaw offset (+0xec); s0,
/// which holds that offset there, takes the new one, and s9, the turn of this frame, adds them (the view follows the
/// angle at that speed at least).
fn on_camera_lock_on_yaw(cx: &mut SiteCx<'_, '_>) -> i32 {
    lock_on_yaw(cx.guest());
    0
}

fn lock_on_yaw(g: &mut GuestCtx<'_>) {
    let node = g.x(layout::MOUSE_LOCK_ON_NODE_REG);
    let by = crate::camera::mouse::lock_on(node, g.w(layout::MOUSE_LOCK_ON_MODE_REG), 0);
    if by != 0.0
        && let Some(offset) = crate::layout::camera::nodes::LOCK_ON_YAW.read(node)
    {
        g.set_vreg_f32(layout::MOUSE_LOCK_ON_OFFSET_VREG, offset);
        add_s(g, layout::MOUSE_LOCK_ON_YAW_TURN_VREG, by);
    }
}

/// `camera.lockOnPitch` (before the pitch paths' join): the mouse's degrees went into the node's pitch (+0xd8), which
/// the code after reads again; s11, the turn of this frame, adds them.
fn on_camera_lock_on_pitch(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let by = crate::camera::mouse::lock_on(g.x(layout::MOUSE_LOCK_ON_NODE_REG), g.w(layout::MOUSE_LOCK_ON_MODE_REG), 1);
    add_s(g, layout::MOUSE_LOCK_ON_PITCH_TURN_VREG, by);
    0
}

/// `camera.lens`: the gameplay view's angle scaled by the mods' field-of-view factors (`longshot/camera`'s
/// `setFovScale`), a mod's camera told it, and a mod's override with a field of view in its place.
fn on_camera_lens(cx: &mut SiteCx<'_, '_>) -> i32 {
    crate::camera::lens::lens(cx.guest());
    0
}

/// Lines a site of Link's life writes says, at most, each (`player.lifeHit`, `player.lifeWrite`).
const LIFE_LINES: u32 = 32;
static LIFE_HIT_LINES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static LIFE_WRITE_LINES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The first [`LIFE_LINES`] writes at `site` that lower Link's own life, said in the log (old, as the game wrote it,
/// as written): which of the two writes a hit goes through.
fn say_life(site: &str, lines: &core::sync::atomic::AtomicU32, g: &GuestCtx<'_>, game: u32) {
    use crate::layout::heart_protection as at;
    let (old, now) = (g.w(at::OLD_REG), g.w(at::NEW_REG));
    if game >= old || !crate::session::is_player(g.x(at::ACTOR_REG)) {
        return;
    }
    if lines.fetch_add(1, core::sync::atomic::Ordering::Relaxed) < LIFE_LINES {
        host_sys::log::info(&format!("damage: Link's life {old} -> {game} at {site}, written {now}"));
    }
}

/// `player.lifeHit`: heart protection keeps Link's life (the mods' damage rules, and their last rules, Damage taken's,
/// made the life at `rules.lifeHit` before this one).
fn on_life_hit(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    let game = g.w(crate::layout::heart_protection::NEW_REG);
    if crate::heart_protection::held_hit_refused(g) {
        host_sys::log::info("actors: a stopped mod's player.kill hit the game held was refused");
    } else if crate::debug::hearts_protected() {
        crate::heart_protection::life_hit(g);
    }
    say_life("player.lifeHit", &LIFE_HIT_LINES, g, game);
    0
}

/// `player.lifeWrite`, the game's other write of a life: Link's last rules (`last`: Damage taken's scale) over the hit
/// it takes off, then heart protection.
fn on_life_write(cx: &mut SiteCx<'_, '_>) -> i32 {
    use crate::layout::heart_protection as at;
    let g = cx.guest();
    let game = g.w(at::NEW_REG);
    if let Some(id) = game_sites::rules::TableId::by_name("rules.life") {
        let (target, life, old) = (g.x(at::ACTOR_REG), g.x(at::FIELD_REG), g.w(at::OLD_REG));
        let next = game_sites::rules::with_live::<crate::rules::LifeTable, _>(id, |t| {
            t.map_or(game, |t| crate::rules::life_last(t, target, life, old, game))
        });
        if next != game {
            g.set_w(at::NEW_REG, next);
        }
    }
    if crate::debug::hearts_protected() {
        crate::heart_protection::life_written(g);
    }
    say_life("player.lifeWrite", &LIFE_WRITE_LINES, g, game);
    0
}

/// `text.boxDraw` (entry): the text box, before the game draws it, to the button prompts (changed while the game
/// runs).
fn on_text_box_draw(cx: &mut SiteCx<'_, '_>) -> i32 {
    crate::prompts::text_draw(cx.guest().x(layout::PROMPTS_BOX_REG));
    0
}

/// `text.boxLayout` (entry): the text box, before its layout looks at its status.
fn on_text_box_layout(cx: &mut SiteCx<'_, '_>) -> i32 {
    crate::prompts::text_layout(cx.guest().x(layout::PROMPTS_BOX_REG));
    0
}

/// `font.glyphRender` (entry): FreeType's glyph slot, before `ft_smooth_render` reads it.
fn on_font_glyph_render(cx: &mut SiteCx<'_, '_>) -> i32 {
    crate::prompts::glyph(cx.guest().x(layout::PROMPTS_GLYPH_REG));
    0
}

/// The upscalers' camera jitter added to the third lane (bytes 8 to 11) of the registers holding the projection's
/// rows 0 (x) and 1 (y); a row not loaded at the site is `None`. The view is x28, its projection at +0x1a8.
fn jitter_rows(g: &mut GuestCtx<'_>, rows: (Option<usize>, Option<usize>)) {
    let projection = g.x(layout::JITTER_VIEW_REG).wrapping_add(layout::JITTER_PROJECTION);
    lens_rows(g, rows, projection);
    let Some(j) = host_sys::features::jitter_clip(projection) else { return };
    add_jitter(g, rows, j);
}

/// A mod camera's lens (`camera.override`'s `lens`) put on the gameplay projection's rows in the registers, before the
/// jitter: one load while no lens is on. The game's own projection in memory is kept, so culling sees its whole view.
fn lens_rows(g: &mut GuestCtx<'_>, rows: (Option<usize>, Option<usize>), projection: u64) {
    // (Third person's lens is the eyes': an override's lens gives way, as its angle does: camera::head)
    if !crate::camera::lens_on() || crate::camera::head::lens().is_some() {
        return;
    }
    let mut p = [0f32; 16];
    for (i, v) in p.iter_mut().enumerate() {
        let Some(f) = crate::mem::read::<f32>(projection, 4 * i as u64) else { return };
        *v = f;
    }
    let Some(lens) = crate::camera::lens_rows(&p) else { return };
    for (axis, row) in [(0, rows.0), (1, rows.1)] {
        let Some(n) = row else { continue };
        let v = lens_register(g.vreg(n), axis, lens);
        g.set_vreg(n, v);
    }
}

/// A projection row held in a vector register (four f32 lanes, lane 0 the low 32 bits of the low half) through a lens.
fn lens_register([lo, hi]: [u64; 2], axis: usize, lens: [f32; 3]) -> [u64; 2] {
    let lanes = [lo as u32, (lo >> 32) as u32, hi as u32, (hi >> 32) as u32].map(f32::from_bits);
    let l = crate::camera::lensed(lanes, axis, lens).map(f32::to_bits);
    [u64::from(l[0]) | (u64::from(l[1]) << 32), u64::from(l[2]) | (u64::from(l[3]) << 32)]
}

fn add_jitter(g: &mut GuestCtx<'_>, rows: (Option<usize>, Option<usize>), j: [f32; 2]) {
    for (row, add) in [(rows.0, j[0]), (rows.1, j[1])] {
        let Some(n) = row else { continue };
        let [lo, hi] = g.vreg(n);
        // (the third lane is the low 32 bits of the register's upper half; the fourth lane is kept)
        let lane = f32::from_bits(hi as u32) + add;
        let hi = (hi & 0xffff_ffff_0000_0000) | u64::from(lane.to_bits());
        g.set_vreg(n, [lo, hi]);
    }
}

/// `jitter.viewRows` (after `ldp q21, q22`: rows 0 and 1 are in q19 and q20).
fn on_jitter_view_rows(cx: &mut SiteCx<'_, '_>) -> i32 {
    let g = cx.guest();
    jitter_rows(g, layout::JITTER_ROWS);
    // (Third person: the record's pose and the lens drawn, for the picture it makes: camera::head)
    let record = g.x(layout::JITTER_VIEW_REG);
    crate::camera::head::on_fill(g, record, layout::JITTER_ROWS);
    0
}

/// `jitter.viewRowX` (after `ldr q26`: row 0).
fn on_jitter_view_row_x(cx: &mut SiteCx<'_, '_>) -> i32 {
    jitter_rows(cx.guest(), layout::JITTER_ROW_X);
    0
}

/// `jitter.viewRowY` (after `ldr q6`: row 1).
fn on_jitter_view_row_y(cx: &mut SiteCx<'_, '_>) -> i32 {
    jitter_rows(cx.guest(), layout::JITTER_ROW_Y);
    0
}

/// `foliage.impostorFlags` (after the performance path's flags are built, #2736): the performance path forces every
/// change of impostor view to finish in one update (bit 16); the scene's choice for that bit (w8) is put back in w9, so
/// the views blend as the scene asks and an explicit request to skip the fade stays.
fn on_foliage_impostor_flags(cx: &mut SiteCx<'_, '_>) -> i32 {
    const SKIP_FADE: u32 = 1 << 16;
    let g = cx.guest();
    let (scene, performance) = (g.w(8), g.w(9));
    g.set_x(9, u64::from((performance & !SKIP_FADE) | (scene & SKIP_FADE)));
    0
}

/// Whether the two pools' flags are the PC's (`HOS_POOL_FLAGS_SITES`, on unless 0; read once).
fn pool_flags_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| host_sys::paths::switch_on_or("HOS_POOL_FLAGS_SITES", true))
}

/// `pool.descFlags` (replaces `mov w1, #0x22` in f_80966440, #2902): the unmapped descriptor pool is CPU_NO_ACCESS
/// (0x21) on PC, nothing on the CPU reads or writes it.
fn on_pool_desc_flags(cx: &mut SiteCx<'_, '_>) -> i32 {
    cx.guest().set_x(1, if pool_flags_on() { 0x21 } else { 0x22 });
    0
}

/// `pool.eventFlags` (replaces `mov w1, #0x12` in f_80f69040, #2902): the 4 KB NVNevent pool is CPU_NO_ACCESS (0x11).
fn on_pool_event_flags(cx: &mut SiteCx<'_, '_>) -> i32 {
    cx.guest().set_x(1, if pool_flags_on() { 0x11 } else { 0x12 });
    0
}

#[cfg(test)]
pub(crate) fn run_site(name: &str, regs: &mut guest::Ctx) -> i32 {
    let callback = callbacks().into_iter().find(|cb| cb.site == name);
    callback.as_ref().zip(SiteId::by_name(name)).map_or(0, |(cb, site)| cb.handler.run_for_test(site, regs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_callback_names_a_site_of_the_def_once() {
        let mut seen = std::collections::HashSet::new();
        for cb in callbacks() {
            assert!(SiteId::by_name(cb.site).is_some(), "{} is not in the site tables", cb.site);
            assert!(seen.insert(cb.site), "{} is installed twice", cb.site);
        }
    }

    #[test]
    fn the_unmapped_pools_are_cpu_no_access() {
        // (#2902: the replaced mov's value; HOS_POOL_FLAGS_SITES unset here, so on)
        for (site, flags) in [("pool.descFlags", 0x21), ("pool.eventFlags", 0x11)] {
            let mut regs = guest::Ctx::zeroed();
            regs.x[1] = 0xdead;
            assert_eq!(run_site(site, &mut regs), 0);
            assert_eq!(regs.x[1], flags, "{site}");
        }
    }

    #[test]
    fn foliage_keeps_the_scenes_fade_choice() {
        // (#2736's check, tests/test_foliage_impostor_flags.py on main: every bit, a skipped fade or not)
        const SKIP_FADE: u64 = 1 << 16;
        const QUALITY_BIT: u64 = 1 << 12;
        for bit in 0..32 {
            for reset in [false, true] {
                let mut scene = (1u64 << bit) | QUALITY_BIT;
                scene = if reset { scene | SKIP_FADE } else { scene & !SKIP_FADE };
                let alternate = (scene ^ 0xa5a5_a5a5) & !QUALITY_BIT;
                let mut regs = guest::Ctx::zeroed();
                regs.x[8] = scene;
                regs.x[9] = alternate | SKIP_FADE;
                assert_eq!(run_site("foliage.impostorFlags", &mut regs), 0);
                assert_eq!(regs.x[8], scene, "the scene's flags kept");
                assert_eq!(regs.x[9], (alternate & !SKIP_FADE) | (scene & SKIP_FADE), "bit {bit}, reset {reset}");
            }
        }
    }

    #[test]
    fn inventory_widget_passes_skip_only_unbound_widgets() {
        let mut regs = guest::Ctx::zeroed();
        regs.x.fill(0x8000_1000);
        for (name, reg) in [
            ("items.inventoryIconWidget", 8),
            ("items.inventoryOpenWidget", 8),
            ("items.inventoryCloseWidget", 8),
            ("items.inventoryFrameWidget", 8),
            ("items.inventoryCursorWidget", 22),
        ] {
            for (widget, skip) in [(0x8000_2000, 0), (0, 1), (0x8000_3000, 0)] {
                regs.x[reg] = widget;
                assert_eq!(run_site(name, &mut regs), skip, "{name}: widget {widget:#x}");
            }
        }
    }

    #[test]
    fn inventory_page_publishes_only_through_its_last_bound_widget() {
        use crate::mem;
        let page = 0x8890_0000;
        let widgets = page + 0x100;
        let row = page + 0x200;
        host_sys::fake::map(page, 0x400);
        assert!(mem::write(page, 0x70, 5u32));
        assert!(mem::write(page, 0x78, widgets));
        assert!(mem::write(row, 0x60, row + 0x80));
        assert!(mem::write_bytes(row + 0x80, 0, b"Pa_M123abcde_Unbound\0"));
        // An earlier hole must retain its index so the bound slot after it can still highlight.
        assert!(mem::write(widgets, 0, page + 0x300));
        assert!(mem::write(widgets, 16, page + 0x320));
        let mut regs = guest::Ctx::zeroed();
        regs.x[19] = page;
        regs.x[22] = 4;
        regs.x[24] = row;
        assert_eq!(run_site("items.inventoryBind", &mut regs), 1);
        assert_eq!(mem::read::<u32>(page, 0x70), Some(3));
        for (index, skip) in [(0, 0), (1, 1), (2, 0), (3, 1), (4, 1)] {
            regs.x[23] = index;
            assert_eq!(run_site("items.inventoryRefreshRow", &mut regs), skip);
        }
    }

    #[test]
    fn inventory_shortcut_puts_custom_tiles_first_without_changing_row_ids() {
        use crate::mem;
        let model = 0x8890_0000;
        host_sys::fake::map(model, 0x2000);
        let pouch = model + 0x600;
        let rows = model + 0x700;
        let tiles = model + 0x800;
        let entries = model + 0x900;
        assert!(mem::write(model, 0x498, 4u32));
        assert!(mem::write(model, 0x49c, 4u32));
        assert!(mem::write(model, 0x4a0, tiles));
        assert!(mem::write(pouch, 8, 4u32));
        assert!(mem::write(pouch, 0x10, rows));
        for i in 0..4u64 {
            let row = model + 0xa00 + i * 0x100;
            let pane = row + 0x80;
            let entry = entries + i * 8;
            assert!(mem::write(rows, i * 8, row));
            assert!(mem::write(row, 0x60, pane));
            assert!(mem::write_bytes(pane, 0, if i >= 2 { b"Pa_M123abcde_Custom\0" } else { b"Pa_ItemIcon_07\0" }));
            assert!(mem::write(tiles, i * 8, entry));
            assert!(mem::write(entry, 0, (1u64 << 32) | i));
        }
        let mut regs = guest::Ctx::zeroed();
        regs.x[19] = model;
        regs.x[21] = pouch;
        run_site("items.shortcutOrder", &mut regs);
        for (i, row) in [2, 3, 0, 1].into_iter().enumerate() {
            let entry = mem::read::<u64>(tiles, i as u64 * 8).unwrap();
            assert_eq!(entry, entries + row * 8);
            assert_eq!(mem::read::<u64>(entry, 0), Some((1u64 << 32) | row));
        }
    }

    #[test]
    fn a_lens_scales_a_registers_row_and_moves_its_third_lane() {
        let pack = |l: [f32; 4]| {
            let b = l.map(f32::to_bits);
            [u64::from(b[0]) | (u64::from(b[1]) << 32), u64::from(b[2]) | (u64::from(b[3]) << 32)]
        };
        let row_x = pack([1.5, 0.0, 0.1, 0.0]);
        assert_eq!(lens_register(row_x, 0, [2.0, 0.5, -0.25]), pack([3.0, 0.0, 0.2 + 1.0, 0.0]), "x: the point's x");
        let row_y = pack([0.0, 2.0, -0.1, 0.0]);
        assert_eq!(lens_register(row_y, 1, [2.0, 0.5, -0.25]), pack([0.0, 4.0, -0.2 - 0.5, 0.0]), "y: the point's y");
    }

    #[test]
    fn the_jitter_goes_to_the_third_lane_only() {
        let mut raw = guest::Ctx::zeroed();
        raw.vreg[19] = [0x1111_2222_3333_4444, (0xaaaa_bbbb_u64 << 32) | u64::from(1.0f32.to_bits())];
        raw.vreg[20] = [7, u64::from(2.0f32.to_bits())];
        let mut g = GuestCtx::new(&mut raw);
        add_jitter(&mut g, layout::JITTER_ROWS, [0.25, -0.5]);
        assert_eq!(raw.vreg[19][0], 0x1111_2222_3333_4444, "lanes 0 and 1 kept");
        assert_eq!(raw.vreg[19][1] >> 32, 0xaaaa_bbbb, "lane 3 kept");
        assert_eq!(f32::from_bits(raw.vreg[19][1] as u32), 1.25);
        assert_eq!(f32::from_bits(raw.vreg[20][1] as u32), 1.5);
    }
}

/// The outcome sites a built-in mod owns: their engine callbacks are the mods' (`ENGINE_CALLBACKS` in each mod's
/// `hooks`), installed by `longshot-game` at start after the core's. `longshot-game`'s tests check that its list
/// installs exactly these.
pub const MOD_OUTCOME_SITES: &[&str] = &[
    "options.voiceWritten",
    "camera.followYaw",
    "player.heartAlert",
    "save.captionMgrSize",
    "save.captionMgrMade",
    "save.captionHeap",
    "save.captionHeapLoad",
    "save.chooseAuto",
    "save.chooseManual",
    "save.captionRefresh",
    "save.listRecord",
    "save.listBack",
    "save.listAnimSkip",
    "save.listWaitUpdate",
    "save.fileSlot",
    "save.fileSlotOther",
    "save.fileSlotThird",
];

#[cfg(test)]
mod coverage {
    use super::*;

    /// Every engine site of the tables the core does not install is a system mod's: listed here so a new
    /// engine site is placed on purpose.
    const SYSTEM_MODS: &[&str] =
        &["shadow.cascadeSize", "shadow.fitSplits", "shadow.fitBasis", "shadow.fitBox", "sprint.link", "sprint.stance"];

    #[test]
    fn every_outcome_site_has_its_engine_callback() {
        let installed: Vec<&str> = callbacks().iter().map(|c| c.site).collect();
        for site in SiteId::all().filter(|s| s.is_outcome()) {
            if MOD_OUTCOME_SITES.contains(&site.name()) {
                assert!(!installed.contains(&site.name()), "{}: a built-in mod's engine callback", site.name());
                continue;
            }
            assert!(installed.contains(&site.name()), "the outcome site {} has no engine callback", site.name());
            assert!(!SYSTEM_MODS.contains(&site.name()), "a system mod cannot own the outcome site {}", site.name());
        }
    }
}
