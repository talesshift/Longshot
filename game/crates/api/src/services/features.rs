//! Which features this game build has (`has()`, a manifest's `requires`): the host's own services always, the game's
//! by what `game-core` found in the build (services.c's `modrt_service_has`, services_game.c's `modrt_game_has`,
//! services_input.c's `modrt_input_game_has`).
//!
//! A feature is matched by its schema name, so a name the schema adds and nothing here knows is absent until a service
//! says it is there. A namespace's feature is false whenever its members all are; a member's is false whenever its
//! namespace's is (the generated thunks check the member's alone).

use std::cell::Ref;
use std::sync::OnceLock;

use game_core::actors::Features as Actors;

use crate::bindings::{Feature, FeatureKind};

use super::host::Drawn;

use super::Services;

/// Features that are here, but Preview: built and tested without the game, absent until a game run shows them
/// (services_game.c kept them false the same way). A camera rig's `collide` casts its rays as `world.ray` does (run in
/// the game: here), its rig's own run still to come.
const PREVIEW_ABSENT: [&str; 2] = ["game.textShown", "camera.override.collide"];

fn state_has(bit: u32) -> bool {
    game_core::state::features() & bit == bit
}

fn player_has(bit: u32) -> bool {
    game_core::player::features() & bit == bit
}

/// Where the game sets Link's controller's speed, each path of his walk, run and swim: `player.setSpeedRate` scales
/// them all, so it is here only when every one is placed (a build placing some would leave some paths unscaled).
const SPEED_SITES: [&str; 4] =
    ["player.speedMove", "player.speedMoveOther", "player.speedSet", "player.speedSetComponent"];

/// The map screen's core sites (`UIMapMenuScreen`'s page set-up, its page loaded into the icons, the icon update each
/// drawn frame, `game/sites/sites.toml`): `longshot/map` works through them, and its members are absent when the
/// build places none (then `game_core::map::available()` says whether all are).
const MAP_SITES: [&str; 3] = ["map.pageSetup", "map.pageLoaded", "map.iconUpdate"];

/// The marker layers' room in the game's place-icon pools, on top of [`MAP_SITES`].
const MAP_LAYER_SITES: [&str; 11] = [
    "map.pageSetup",
    "map.pageLoaded",
    "map.iconUpdate",
    "map.placeListSize",
    "map.placeListCount",
    "map.placeSlotsSize",
    "map.placeSlotsSizeOther",
    "map.placeSlotsCount",
    "map.slotNamesSize",
    "map.slotNamesSizeOther",
    "map.slotNamesCount",
];

/// The game icons' overrides, on top of [`MAP_SITES`].
const MAP_OVERRIDE_SITES: [&str; 12] = [
    "map.pageSetup",
    "map.pageLoaded",
    "map.iconUpdate",
    "map.chestShown",
    "map.chestDone",
    "map.bossShown",
    "map.tabletsShown",
    "map.minimapTicks",
    "map.placeShown",
    "map.totals",
    "map.totalsOther",
    "map.totalsThird",
];

/// `longshot/ui`'s map surface (`mount(el, { surface: "map" })`): over the pause map, over the minimap. Both ride on the
/// map screen's engine, as `longshot/map` does.
const UI_MAP_SURFACES: [&str; 2] = ["ui.surface.map", "ui.surface.minimap"];

/// A member of `longshot/map` or `longshot/navi` (or one of the two namespaces), or the UI's map surfaces.
fn is_map(name: &str) -> bool {
    let member = |prefix: &str| is_member(name, prefix);
    member("map") || member("navi") || UI_MAP_SURFACES.contains(&name)
}

/// Whether this build places the site `site` ([`game_sites::placed`]); a unit test may stand a placement of its own in
/// for this thread (`with_placed` in this file's tests), as no fake build places some of a feature's sites and not
/// others.
fn placed(site: &str) -> bool {
    #[cfg(test)]
    if let Some(p) = tests::PLACED.with(std::cell::Cell::get) {
        return p(site);
    }
    game_sites::placed(site)
}

fn actors_have(f: Actors) -> bool {
    game_core::actors::features().contains(f)
}

fn scale_has(k: game_core::rules::ScaleKind) -> bool {
    game_core::rules::scale_features().contains(&k)
}

impl Services {
    /// Whether this game build has the feature (the generated thunks' `has`, on every call): a bit kept from the first
    /// ask after an input changed ([`Services::features_changed`]); the content stage's declarations and the
    /// [`live`] features asked each time.
    #[must_use]
    pub fn feature(&self, f: Feature) -> bool {
        let fixed = fixed();
        if fixed.stage.get(f) && !self.content_staged() {
            return false;
        }
        if fixed.live.get(f) {
            return self.asked().has(f);
        }
        if let Some(here) = &*self.features_here.borrow() {
            return here.get(f);
        }
        let asked = self.asked();
        let here = FeatureBits::of(|g| !fixed.live.get(g) && asked.has(g));
        drop(asked);
        let has = here.get(f);
        *self.features_here.borrow_mut() = Some(here);
        has
    }

    /// The kept answers of [`Services::feature`] dropped: one of their inputs changed. The services' own inputs (the
    /// hosts, the previews, the removed features) call it; what the game build has is fixed for a run, so only a fake
    /// game whose build changes (another version, or a site taken away: `allowPause(false)` and the like) calls it
    /// from outside.
    pub fn features_changed(&self) {
        self.features_here.borrow_mut().take();
    }

    /// Preview features a fake game has (`Longshot.exe mod test`, a test's `allowTextShown`): here, as a game run that
    /// showed them would make them. Never the game's own: its previews are absent until a run shows them.
    pub fn set_previews_on(&self, names: Vec<String>) {
        *self.previews_on.borrow_mut() = names;
        self.features_changed();
    }

    /// Features this game lacks whatever it has, as a build lacks a feature whose hook site is not placed yet: a fake
    /// game's (`Longshot.exe mod test`, a test's `game.removeFeature`). A namespace's members go with it.
    pub fn set_removed_features(&self, names: Vec<String>) {
        *self.removed_features.borrow_mut() = names;
        self.features_changed();
    }

    /// The inputs of [`named_with`] the services hold, read once for many features.
    fn asked(&self) -> Asked<'_> {
        let hosts = self.hosts.borrow();
        Asked {
            removed: self.removed_features.borrow(),
            previews: self.previews_on.borrow(),
            audio_groups: hosts.audio.as_ref().is_some_and(|a| a.groups_known()),
            drawn: hosts.drawn,
        }
    }
}

/// What a feature's answer is made of besides the game build: the features a fake game took away and its previews,
/// whether the audio mix knows the game's groups, what the renderer draws.
struct Asked<'a> {
    removed: Ref<'a, Vec<String>>,
    previews: Ref<'a, Vec<String>>,
    audio_groups: bool,
    drawn: Drawn,
}

impl Asked<'_> {
    fn has(&self, f: Feature) -> bool {
        let name = f.name();
        let removed = self.removed.iter().any(|r| is_member(name, r));
        !removed && named_with(name, f.kind(), self.audio_groups, self.drawn, Some(&self.previews))
    }
}

/// Whether `name` is `prefix` or one of its members (`prefix.*`).
fn is_member(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|t| t.is_empty() || t.starts_with('.'))
}

/// One bit a feature, at its place in [`Feature::ALL`].
pub(super) struct FeatureBits(Box<[u64]>);

impl FeatureBits {
    fn of(mut has: impl FnMut(Feature) -> bool) -> Self {
        let mut words = vec![0u64; Feature::ALL.len().div_ceil(64)];
        for f in Feature::ALL {
            if has(f) {
                let i = f as usize;
                words[i / 64] |= 1 << (i % 64);
            }
        }
        Self(words.into_boxed_slice())
    }

    fn get(&self, f: Feature) -> bool {
        let i = f as usize;
        (self.0[i / 64] >> (i % 64)) & 1 != 0
    }
}

/// What a feature is, whatever the run: a content stage's declaration, or one asked each time.
struct Fixed {
    stage: FeatureBits,
    live: FeatureBits,
}

fn fixed() -> &'static Fixed {
    static FIXED: OnceLock<Fixed> = OnceLock::new();
    FIXED.get_or_init(|| Fixed {
        stage: FeatureBits::of(|f| is_stage_declaration(f.name())),
        // (a namespace or a module may answer by its members: asked each time when one of them is)
        live: FeatureBits::of(|f| {
            live(f.name())
                || matches!(f.kind(), FeatureKind::Namespace | FeatureKind::Module)
                    && Feature::ALL.iter().any(|m| is_member(m.name(), f.name()) && live(m.name()))
        }),
    })
}

/// Features whose answer can change at any time: the network's (the host says whether its engine is up) and the
/// shape casts' (their classes are read from the game's memory, there once the game has made them: `game_core::rays`),
/// and the map hold's (a rebuild while the game runs may give the game its own files again: `crate::map_hold`).
fn live(name: &str) -> bool {
    is_member(name, "net") || is_member(name, "ipc") || SHAPE_CASTS.contains(&name) || name == HOLD_MAP
}

/// The map hold's feature (`crate::map_hold`).
const HOLD_MAP: &str = "game.holdMap";

/// Whether this build has the game's side of a map's hold: the map watch's loads, and the game's flags the after-load
/// graph waits on.
fn hold_here() -> bool {
    use game_core::state::field as st;
    state_has(st::LOADING | st::MAP) && game_core::locations::Location::flags_setBool.func().is_some()
}

/// The casts and overlaps of a shape (`game_core::rays::SHAPES`).
const SHAPE_CASTS: [&str; 2] = ["world.cast", "world.overlap"];

/// The names of the features this game build has, given whether the audio mix knows the game's groups and what the
/// renderer draws: what the loader's resolve is given at the start, before the services are made (`Hosts::audio`'s
/// `groups_known`, `Hosts::drawn`). The content stage's declarations are among them: the game runs every loading
/// mod's content module at the start (`Loader::content_stage`), so a manifest that requires one is met. So is the map
/// hold, which the start serves only once it knows which mods load (`crate::map_hold`).
#[must_use]
pub fn present(audio_groups: bool, drawn: Drawn) -> Vec<String> {
    Feature::ALL
        .iter()
        .filter(|f| {
            named(f.name(), f.kind(), audio_groups, drawn)
                || (f.name() == HOLD_MAP && crate::map_hold::may_be_served() && hold_here())
        })
        .map(|f| f.name().to_owned())
        .collect()
}

/// A content stage's declaration (`content.item`, `content.patch`, ...; not `content.read`, the game's data, read
/// without a stage). `has()` answers yes once a content stage has begun this session (one runs now, or one's
/// declarations were added: the game runs the stage at the start, `Loader::content_stage`); in a session where no mod
/// had content, no.
fn is_stage_declaration(name: &str) -> bool {
    name.starts_with("content.") && name != "content.read" && !name.starts_with("content.read.")
}

/// Whether the renderer draws what the feature of that name asks of it (true for one that asks nothing of it).
fn drawn_for(name: &str, drawn: Drawn) -> bool {
    match name {
        "permissions.request" => drawn.prompts,
        "gfx.effect" | "gfx.outputEffect" => drawn.effects,
        "gfx.model" | "gfx.world.model" => drawn.world && drawn.models,
        "gfx.coat" => drawn.coat,
        _ if name == "gfx.world" || name.starts_with("gfx.world.") => drawn.world,
        _ if name == "gfx.programs" || name.starts_with("gfx.programs.") => drawn.programs,
        _ => true,
    }
}

/// The hook sites a feature works through, any one of them enough (a feature its build's site table places none of
/// is absent: its functions may be in the build, but no hook calls them). Empty: it needs none of these.
fn sites_of(name: &str) -> &'static [&'static str] {
    let member = |prefix: &str| is_member(name, prefix);
    match name {
        _ if member("map.layer") || member("map.add") => &MAP_LAYER_SITES,
        _ if member("map.override") => &MAP_OVERRIDE_SITES,
        _ if member("map") || UI_MAP_SURFACES.contains(&name) => &MAP_SITES,
        _ if member("navi.say") => &["navi.voiceTick"],
        _ if member("rules.damageTaken") || member("rules.damageDealt") => &["rules.lifeHit"],
        _ if member("rules.actorLife") => &["rules.lifeInitMax", "rules.lifeInit"],
        _ if member("rules.heals") => &["rules.heal"],
        _ if member("rules.falls") => &["rules.fall"],
        _ if member("rules.rupees") => &["rules.rupees"],
        _ if member("rules.rewards") => &["rewards.drop", "rewards.dropOther", "rewards.content", "rewards.gift"],
        _ if member("rules.prices") => &["rules.price", "rules.priceOther"],
        _ if member("rules.bottles") => &["rules.bottle"],
        "actors.setLife"
        | "actors.damage"
        | "actors.setPosition"
        | "actors.setRotation"
        | "actors.setVelocity"
        | "actors.setVisible"
        | "player.kill"
        | "player.resetAirPeak" => &["actors.write"],
        "actors.attach" | "actors.detach" | "actors.attached" => &["actors.bind"],
        "actors.answer" => &["actors.answers.isDead", "actors.answers.isThrown", "actors.answers.isPutAway"],
        "actors.light" => &["actors.lights"],
        "actors.pose" | "actors.poseBone" | "actors.setPose" | "actors.clearPose" => {
            &["actors.pose", "actors.poseInline", "actors.poseLoop", "actors.poseCall", "actors.poseCallOther"]
        }
        "actors.freeze" => &["actors.hold"],
        "actors.setMaterialVisible" => &["actors.material"],
        // (Link's speed rate scales the speeds the game sets on his controller at these sites, as Movement speed does:
        //  all four are needed, `named_with` checks that; any one here only lets that check run)
        "player.setSpeedRate" | "player.clearSpeedRate" | "player.state.gait" => &SPEED_SITES,
        // (the mods' preferred target is taken where the attention system picks Link's lock-on)
        "player.preferTarget" | "player.clearPreferredTarget" => &["player.lockOnPick"],
        "player.setAttentionScoring" | "player.clearAttentionScoring" => &[
            "player.attentionScoreWeight",
            "player.attentionRange",
            "player.attentionRangeOther",
            "player.attentionBroadRange",
            "player.attentionCone",
            "player.attentionConeOther",
            "player.attentionScreen",
            "player.attentionScreenOther",
        ],
        "player.setAttentionScoring.directLockSwitch" => &["player.attentionLockOnSwitch"],
        "player.roll" => &[
            "player.rollButton",
            "player.rollPrompt",
            "player.rollStart",
            "player.rollEnter",
            "player.rollStick",
            "player.rollTurn",
        ],
        "player.setRollRate" | "player.clearRollRate" => &["actors.animAdvance"],
        "actors.play" | "actors.expression" | "actors.setAnimVar" | "actors.stopAnimation" => &["actors.animate"],
        "actors.setAnimRate" | "actors.clearAnimRate" => &["actors.animAdvance"],
        "actors.setAnimationRules" | "actors.clearAnimationRules" | "actors.animated" => &["actors.animPlay"],
        // (the spawner works from Link's update, player.update: not the actors' own site)
        "actors.spawn" | "actors.remove" | "actors.despawn" => &[],
        // (a blocked hit: the game's guard function, noted by the core's own site)
        "actors.guarded" => &["actors.guard"],
        _ if member("actors") => &["actors.update"],
        // (the title list's entry: shown and read from the menu screens' update)
        _ if member("game.titleMenu") && !matches!(name, "game.titleMenu" | "game.titleMenu.replaceButton") => {
            &["menu.update"]
        }
        "items.checked" | "items.grant" | "items.pending" | "items.remove" => &["items.pouchAdd"],
        "items.granted" => &["items.pouchAdded"],
        "camera.override.near" | "camera.setFovScale" => &["camera.lens"],
        // (all of each are needed, `named_with` checks that)
        "camera.setAutoTurn" => &game_core::camera::turn::AUTO_TURN_SITES,
        "camera.setLockOnMode" => &game_core::camera::turn::LOCK_ON_SITES,
        "camera.override.drivePlayerFacing" => &["camera.update"],
        "camera.override.roll" => &["camera.view"],
        "camera.override.lens" => &["camera.lens", "jitter.viewRows", "jitter.viewRowX", "jitter.viewRowY"],
        "camera.override.collide" => &["physics.stepped", "physics.steppedOther"],
        "game.songPlayed" => &["ocarina.melody"],
        // (the effect links' name read, where the mods' rules give an effect another's name or none)
        _ if member("gfx.particles") => game_core::particles::SITES,
        // (the game's own screen effects, where it draws them)
        "gfx.setPost" => game_core::postfx::SITES,
        // (every list of the effects playing, made as long as the slots the patch raises)
        "content.particleLimit" => game_core::particles::LIMIT_SITES,
        // (the lock-on cursor's arrows: the attention system's own hide, game_core::hud::lock_on)
        "ui.hud.lockOn" => &[game_core::hud::lock_on::SITE, game_core::hud::lock_on::SCREEN_SITE],
        _ => &[],
    }
}

/// Whether the feature of that name and kind is here (`audio_groups`: the audio mix knows the game's groups;
/// `drawn`: what the renderer draws).
fn named(name: &str, kind: FeatureKind, audio_groups: bool, drawn: Drawn) -> bool {
    named_with(name, kind, audio_groups, drawn, None)
}

/// A build report has no running services. In a simulated game, even an empty preview list
/// is deliberate: the fixture must supply a producer before its events can be tested.
fn named_with(name: &str, kind: FeatureKind, audio_groups: bool, drawn: Drawn, previews: Option<&[String]>) -> bool {
    use game_core::state::field as st;
    let enabled = || previews.is_some_and(|names| names.iter().any(|p| p == name));
    if (PREVIEW_ABSENT.contains(&name) && !enabled()) || !drawn_for(name, drawn) {
        return false;
    }
    // (a stand-in's map screens, the fake game's: here whatever the build places)
    if drawn.map && is_map(name) {
        return true;
    }
    // (a mod's PNG as a marker's picture: the host's textures bound on the game's panes, with the game's pictures)
    if name == "map.layer.file" && !game_core::map::host_pictures_available() {
        return false;
    }
    let sites = sites_of(name);
    if !sites.is_empty() && !sites.iter().any(|s| placed(s)) {
        return false;
    }
    // (the map's and Navi's members need every site of theirs: a layer with no room in the pools, or an override
    //  whose kind's site is missing, would be taken and never drawn)
    if is_map(name) && !sites.iter().all(|s| placed(s)) {
        return false;
    }
    // (the UI's map surfaces: the UI's own, but there only with the map screen's engine, before the UI's own prefix)
    if UI_MAP_SURFACES.contains(&name) {
        return game_core::map::available();
    }
    // (every site of the limit's, not any of them: the call asks the same)
    if name == "content.particleLimit" {
        return game_core::particles::limit_available();
    }
    // (the game's own screen effects: every site and the programs' picker, before gfx's own prefix)
    if name == "gfx.setPost" {
        return game_core::postfx::available();
    }
    // (the game's particle effects by name: both sites, before gfx's own prefix)
    if is_member(name, "gfx.particles") {
        return game_core::particles::available();
    }
    // (the lock-on cursor's hide: its two sites, before the UI's own prefix)
    if name == "ui.hud.lockOn" {
        return game_core::hud::lock_on::available();
    }
    if let Some(own) = host_own(name) {
        return own;
    }
    // (a Preview feature a fake game shows, its sites placed: there, as a game run that showed it would make it)
    if PREVIEW_ABSENT.contains(&name) && enabled() {
        return true;
    }
    let items = game_core::items::features();
    let rules = game_core::rules::features();
    let grapple = |feature: &str, placed: fn() -> bool| {
        if host_sys::FAKE
            && let Some(names) = previews
        {
            names.iter().any(|p| p == feature)
        } else {
            placed()
        }
    };
    let grapple_bounces = || grapple("rules.grappleBounces.add", game_core::grapple::placed);
    let grapple_reach = || grapple("rules.grappleReach.add", game_core::grapple::reach::placed);
    match name {
        "game.songbookPreview" => {
            let producer =
                if host_sys::FAKE && previews.is_some() { enabled() } else { game_core::songbook::available() };
            producer && state_has(st::MODE | st::LOADING | st::MAP)
        }
        // (all of its sites, not any of them)
        "game.pauseMenu.addPage" => game_core::menus::pause_pages::pages_available(),
        "game.pauseMenu.addFooterButton" => game_core::menus::pause_pages::footer_available(),
        "game.pauseMenu" | "game.pauseMenu.addButton" => game_core::pause_buttons::available(),
        "game.titleMenu" | "game.titleMenu.replaceButton" => game_core::title_menu::available(),
        // (a mod's own entry: the text box's class and the list's fields; the menu screens' update checked above)
        "game.titleMenu.setEntry"
        | "game.titleMenu.removeEntry"
        | "game.titleMenu.setCapture"
        | "game.titleMenu.entry"
        | "game.titleMenu.entryPressed"
        | "game.titleMenu.entryFocusChanged" => game_core::title_menu::entry::available(),
        "game.flags"
        | "game.flags.get"
        | "game.flags.has"
        | "game.flags.placement"
        | "game.flags.getMany"
        | "game.flags.placements"
        | "game.flags.evaluate"
        | "game.flags.enumValue"
        | "game.flags.enumValues"
        | "game.flags.getFloat"
        | "game.flags.getArray"
        | "game.flags.enumArray"
        | "game.flags.text"
        | "game.flags.exists"
        | "game.flags.kind"
        | "game.flagChanged"
        | "game.flagsChanged"
        | "game.paused"
        | "game.skipsCutscenes"
        | "game.songPlayed" => true,
        "game.state" | "game.after" | "game.saveWriting" => state_has(st::MODE),
        "game.state.timeOfDay" => state_has(st::TIME_OF_DAY),
        "game.mapLoading" | "game.mapLoaded" => state_has(st::LOADING | st::MAP),
        // (only where the start served it: a loading mod may call it)
        HOLD_MAP => crate::map_hold::served() && hold_here(),
        "game.flags.set" => game_core::locations::Location::flags_setBool.func().is_some(),
        "game.flags.set.enum" => game_core::locations::Location::flags_setEnum.func().is_some(),
        "game.pause" => state_has(st::MODE) && game_core::pause::features() & game_core::pause::feature::HOLD != 0,
        "player" | "player.state" => player_has(game_core::player::field::PRESENT),
        "player.magic" => game_core::magic::read_available(),
        "player.refillMagic" => game_core::magic::refill_available(),
        "player.setFullMagicHighlight" => game_core::magic::highlight_available(),
        "player.state.position" => player_has(game_core::player::field::POS),
        "player.state.velocity" => player_has(game_core::player::field::VEL),
        "player.state.life" => player_has(game_core::player::field::LIFE),
        // (Link's defeat is the hit actors.damage makes, on his own actor)
        "player.kill" => actors_have(Actors::DAMAGE | Actors::LIFE),
        "player.state.maxLife" => player_has(game_core::player::field::MAX_LIFE),
        "player.state.rupees" => player_has(game_core::player::field::RUPEES),
        "player.state.maxRupees" => player_has(game_core::player::field::WALLET),
        "player.state.skulltulas" => player_has(game_core::player::field::TOKENS),
        "player.state.heartPieces" => player_has(game_core::player::field::PIECES),
        "player.state.airPeakY" => player_has(game_core::player::field::AIR_PEAK),
        // (Link's actor, named through the list)
        "player.actor" => player_has(game_core::player::field::PRESENT) && actors_have(Actors::LIST),
        // (the attention system's variable named in this build; the actor named through the list)
        "player.target" => player_has(game_core::player::field::TARGET) && actors_have(Actors::LIST),
        // (Navi's owner and class named in this build; the actor named through the list)
        "player.attention" => player_has(game_core::player::field::ATTENTION) && actors_have(Actors::LIST),
        // (the attention component's class and the game's clear of its candidates named in this build)
        "player.blockLockOn" => {
            player_has(game_core::player::field::PRESENT) && game_core::player::block_lock_on_available()
        }
        // (the attention system's update named in this build; the actor named through the list)
        "player.preferTarget" | "player.clearPreferredTarget" => {
            game_core::player::prefer_target_available() && actors_have(Actors::LIST)
        }
        "player.setAttentionScoring" | "player.clearAttentionScoring" => {
            game_core::player::attention_scoring_available()
        }
        "player.setAttentionScoring.directLockSwitch" => game_core::player::direct_lock_switch_available(),
        "player.resetAirPeak" => player_has(game_core::player::field::PRESENT | game_core::player::field::AIR_PEAK),
        "player.set" => {
            use game_core::player::field as p;
            player_has(p::LIFE | p::MAX_LIFE | p::RUPEES)
        }
        "player.setPosition" => player_has(game_core::player::field::PRESENT) && actors_have(Actors::WRITE_POS),
        "player.provideStat" => player_has(game_core::player::field::PIECES),
        "player.setSpeedRate" | "player.clearSpeedRate" => {
            player_has(game_core::player::field::PRESENT) && SPEED_SITES.iter().all(|s| placed(s))
        }
        // (his gait is classed at the same four sites, against his run: the build's speeds known)
        "player.state.gait" => {
            player_has(game_core::player::field::PRESENT)
                && game_core::debug::speeds_known()
                && SPEED_SITES.iter().all(|s| placed(s))
        }
        "player.speeds" => player_has(game_core::player::field::PRESENT) && game_core::debug::speeds_known(),
        "player.state.rolling" => player_has(game_core::player::field::ROLLING),
        // (his rolls started at its sites, on the build whose actions' numbers are known)
        "player.roll" => player_has(game_core::player::field::ROLLING) && game_core::roll::available(),
        // (his rolls told by his action, scaled where his animations advance)
        "player.setRollRate" | "player.clearRollRate" => {
            player_has(game_core::player::field::ROLLING) && game_core::anim::features().rate
        }
        "player.setAge.whileHere" | "world.travel.whileHere" => {
            use game_core::locations::Location;
            // These are build placements. The player and managers themselves need only be live when asked.
            placed("player.update")
                && placed("menu.update")
                && Location::actors_vtable.addr() != 0
                && Location::flags_manager.addr() != 0
                && Location::state_eventMgr.addr() != 0
                && player_has(game_core::player::field::PRESENT)
                && state_has(st::MODE | st::MAP | st::LOADING | st::AGE | st::EVENT)
        }
        "player.setAge"
        | "world"
        | "world.destinations"
        | "world.travel"
        | "world.travel.starter"
        | "world.states"
        | "world.state"
        | "world.setState" => true,
        // (the closest-point call, the manager's variable and the update's site found in this build: game_core::nav)
        "nav" | "nav.closest" => game_core::nav::features() & game_core::nav::CLOSEST != 0,
        "nav.path" => game_core::nav::features() & game_core::nav::PATH != 0,
        // (the query, its filter and both step sites found in this build: game_core::rays)
        "world.ray" => game_core::rays::features() & game_core::rays::ON != 0,
        // (and the game's every-hit ray query: its constructor, its hit list's vtable and clear)
        "world.rayAll" => game_core::rays::features() & game_core::rays::ALL != 0,
        _ if SHAPE_CASTS.contains(&name) => game_core::rays::features() & game_core::rays::SHAPES != 0,
        // (the catalogue ships with Longshot; its states read flags every build has)
        "progress" | "progress.catalogue" | "progress.lists" | "progress.details" | "progress.text"
        | "progress.states" | "progress.changed" => true,
        "items" => items.checked || items.granted || items.give || items.held,
        "items.checked" | "items.checksReset" => items.checked,
        "items.granted" => items.granted,
        "items.grant" | "items.pending" | "items.remove" => items.give,
        "items.held" => items.held,
        "items.equipmentEligible" | "items.setEquipment" | "items.clearEquipment" => game_core::gear::available(),
        "items.equipmentWorn" | "items.equipmentChanged" => game_core::gear::available(),
        "items.equipmentConfirmed" | "items.setClearOnReselect" => {
            let simulated = host_sys::FAKE && previews.is_some();
            let producer = if simulated { enabled() } else { game_core::gear::cards::placed() };
            producer
                && game_core::gear::cards::available()
                && (name != "items.setClearOnReselect" || simulated || game_core::gear::cards::can_clear())
        }
        "items.setEquipmentWorn" | "items.setAccessoryWorn" => game_core::gear::wear_available(),
        "items.nativeItemEligible" | "items.nativeItemSelected" | "items.selectNativeItem" => {
            game_core::quick_select::selection_available()
        }
        "items.setQuickSelectHidden" => game_core::quick_select::filter_available(),
        "items.registerUsable" | "items.isSelected" | "items.setUsableCount" => game_core::equipment::available(),
        "content.item.independentSlot" => game_core::equipment::independent_slots_available(),
        "rules" | "rules.remove" => rules.damage || rules.spawn || grapple_bounces() || grapple_reach(),
        "rules.damageTaken" | "rules.damageTaken.add" | "rules.damageDealt" | "rules.damageDealt.add" => rules.damage,
        "rules.actorLife" | "rules.actorLife.add" => rules.spawn,
        "rules.skips" | "rules.skips.add" => true,
        "rules.grappleBounces" | "rules.grappleBounces.add" => grapple_bounces(),
        "rules.grappleReach" | "rules.grappleReach.add" | "rules.grappleReach.addExtreme" => grapple_reach(),
        "rules.rewards" | "rules.rewards.add" => game_core::rewards::features(),
        "rules.heals" | "rules.heals.add" => scale_has(game_core::rules::ScaleKind::Heal),
        "rules.falls" | "rules.falls.add" => scale_has(game_core::rules::ScaleKind::Fall),
        "rules.rupees" | "rules.rupees.add" => scale_has(game_core::rules::ScaleKind::Rupees),
        "rules.bottles" | "rules.bottles.add" => game_core::rewards::bottles_features(),
        "rules.prices" | "rules.prices.add" => game_core::rewards::prices_features(),
        "actors"
        | "actors.list"
        | "actors.info"
        | "actors.alive"
        | "actors.spawned"
        | "actors.removed"
        | "actors.lifted"
        | "actors.thrown"
        | "actors.dropped"
        | "actors.lifted.lifter" => actors_have(Actors::LIST),
        "actors.died" => actors_have(Actors::LIFE),
        "actors.setLife" => actors_have(Actors::WRITE_LIFE),
        "actors.damage" => actors_have(Actors::DAMAGE),
        "actors.setPosition" => actors_have(Actors::WRITE_POS),
        "actors.setRotation" => actors_have(Actors::WRITE_ROT),
        "actors.setVelocity" => actors_have(Actors::WRITE_VEL),
        "actors.setVisible" => actors_have(Actors::WRITE_SHOWN),
        "actors.light" => actors_have(Actors::LIGHT),
        "actors.info.target" => actors_have(Actors::LIST | Actors::TARGET),
        "actors.info.behaviour" => actors_have(Actors::LIST | Actors::BEHAVIOUR),
        // (Longshot's own note of who directs whom: the list alone)
        "actors.direct" | "actors.letGo" | "actors.info.directedBy" => actors_have(Actors::LIST),
        "actors.attach" | "actors.detach" | "actors.attached" => {
            game_core::attach::features() && actors_have(Actors::LIST)
        }
        "actors.answer" => game_core::queries::features() != 0 && actors_have(Actors::LIST),
        "actors.materials" | "actors.setMaterialVisible" => {
            game_core::materials::features() && actors_have(Actors::LIST)
        }
        "actors.pose" | "actors.poseBone" | "actors.setPose" | "actors.clearPose" => {
            game_core::pose::features().pose && actors_have(Actors::LIST)
        }
        "actors.freeze" => game_core::pose::features().hold && actors_have(Actors::LIST),
        "actors.animation" | "actors.faceNames" => game_core::anim::features().read && actors_have(Actors::LIST),
        // (the keys are read of the live table; a play is a write of its own, made through the game's play by name)
        "actors.sounds" => actors_have(Actors::LIST),
        "actors.playSound" => actors_have(Actors::LIST | Actors::SOUND),
        "actors.play" | "actors.expression" | "actors.setAnimVar" | "actors.stopAnimation" => {
            game_core::anim::features().ask && actors_have(Actors::LIST)
        }
        "actors.setAnimRate" | "actors.clearAnimRate" => game_core::anim::features().rate && actors_have(Actors::LIST),
        "actors.setAnimationRules" | "actors.clearAnimationRules" | "actors.animated" => {
            game_core::anim::features().hook && actors_have(Actors::LIST)
        }
        "actors.damaged" => actors_have(Actors::LIFE) && rules.damage,
        "actors.guarded" => actors_have(Actors::LIFE),
        "actors.spawn" | "actors.remove" => game_core::spawn::features().spawn && actors_have(Actors::LIST),
        "actors.despawn" => game_core::spawn::features().despawn && actors_have(Actors::LIST),
        "camera" | "camera.state" | "camera.state.fov" | "camera.override" => state_has(st::MODE),
        // (the core's lens: through camera.lens, above)
        "camera.setFovScale" => state_has(st::MODE),
        // (a build placing some of a switch's sites would stop some of the camera's turns and not others)
        "camera.setAutoTurn" | "camera.setLockOnMode" => {
            state_has(st::MODE) && sites_of(name).iter().all(|s| placed(s))
        }
        // (a rig's options: each through its site, above)
        "camera.override.near" => state_has(st::MODE),
        // (the view site writes a rolled view's matrix; the lens is put on the projection's rows at the jitter sites)
        "camera.override.roll" | "camera.override.lens" => state_has(st::MODE),
        // (and the view site, where the game's own view shows how its camera's yaw turns the view)
        "camera.override.drivePlayerFacing" => state_has(st::MODE) && game_sites::placed("camera.view"),
        "camera.override.collide" => state_has(st::MODE) && game_core::rays::features() & game_core::rays::ON != 0,
        "camera.follow" => state_has(st::MODE) && actors_have(Actors::LIST),
        "audio.setGroupVolume" | "audio.duck" => audio_groups,
        // (the map screen's engine: its sites placed and every offset it reads found in this build; the layers also
        //  need the pools grown for their markers)
        _ if is_map(name) && sites_of(name) == MAP_LAYER_SITES => game_core::map::markers_available(),
        _ if is_map(name) => game_core::map::available(),
        "net" | "net.connect" | "net.fetch" => host_sys::net::available(host_sys::net::Kind::WebSocket),
        "ipc" | "ipc.connect" => host_sys::net::available(host_sys::net::Kind::Ipc),
        // (this Longshot reads the field: the game build decides nothing)
        _ if kind == FeatureKind::Manifest => true,
        // (a namespace or a module the lists above do not name: here when one of its members is)
        _ if matches!(kind, FeatureKind::Namespace | FeatureKind::Module) => {
            let prefix = format!("{name}.");
            Feature::ALL
                .iter()
                .filter(|f| f.name().starts_with(&prefix) && !matches!(f.kind(), FeatureKind::Namespace))
                .any(|f| named_with(f.name(), f.kind(), audio_groups, drawn, previews))
        }
        _ => false,
    }
}

/// The host's own services, in every build: `Some(true)`; `None` for one the game decides.
fn host_own(name: &str) -> Option<bool> {
    const OWN: [&str; 27] = [
        "log",
        "game",
        "game.frame",
        "game.update",
        "settings",
        "permissions",
        "dev",
        "time",
        "stopping",
        "mods",
        "worker",
        "gfx",
        "content",
        "files",
        "memory",
        "romfs",
        "hooks",
        "storage",
        "input",
        "ui",
        "audio",
        "settingsHost",
        "modsHost",
        "progressHost",
        "i18n",
        "stats",
        "benchmark",
    ];
    const OWN_PREFIXES: [&str; 21] = [
        "log.",
        "settings.",
        "permissions.",
        "dev.",
        "time.",
        "gfx.",
        "content.",
        "files.",
        "memory.",
        "romfs.",
        "hooks.",
        "storage.",
        "input.",
        "ui.",
        "audio.",
        "settingsHost.",
        "modsHost.",
        "progressHost.",
        "i18n.",
        "stats.",
        "benchmark.",
    ];
    if name == "has" || OWN.contains(&name) {
        return Some(true);
    }
    // Independent item slots depend on the build's inventory sites, the audio groups on the mix.
    if matches!(name, "content.item.independentSlot" | "audio.setGroupVolume" | "audio.duck") {
        return None;
    }
    // (a saved flag of the content stage: Preview until a run shows a save keeping one)
    if name == "content.flag.saved" {
        return Some(false);
    }
    // (texture packs and recipes: the game side reads them at the start (api::textures) and the renderer replaces at
    // upload, in every build)
    if name == "gfx.textures" {
        return Some(true);
    }
    OWN_PREFIXES.iter().any(|p| name.starts_with(p)).then_some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether a site is placed, as a test says.
    type Placement = fn(&str) -> bool;

    thread_local! {
        /// A placement standing in for this build's site table, on this thread ([`with_placed`]).
        pub(super) static PLACED: std::cell::Cell<Option<Placement>> = const { std::cell::Cell::new(None) };
    }

    /// `f` run with `placed` standing in for the build's site table on this thread.
    fn with_placed<T>(placed: Placement, f: impl FnOnce() -> T) -> T {
        PLACED.with(|c| c.set(Some(placed)));
        let out = f();
        PLACED.with(|c| c.set(None));
        out
    }

    #[test]
    fn guarded_travel_requires_both_player_and_menu_updates() {
        use game_core::locations::{Location, fake};
        host_sys::fake::reset();
        fake::reset();
        fake::set_for_build(game_core::layout::queries::BUILD);
        for name in ["player.setAge.whileHere", "world.travel.whileHere"] {
            let feature = Feature::ALL.iter().find(|f| f.name() == name).expect("guard in the schema");
            assert!(matches!(feature.kind(), FeatureKind::Option));
            let here = || named(name, feature.kind(), false, Drawn::default());
            assert!(with_placed(|_| true, here), "the build has the guard before a game starts");
            assert!(!with_placed(|s| s != "player.update", here));
            assert!(!with_placed(|s| s != "menu.update", here));
            for location in [Location::flags_manager, Location::state_eventMgr, Location::actors_vtable] {
                let saved = location.addr();
                assert_ne!(saved, 0, "the supported build names {location:?}");
                fake::set(location, 0);
                assert!(!with_placed(|_| true, here), "{name} without {location:?}");
                fake::set(location, saved);
            }
        }
        fake::reset();
    }

    /// `player.setSpeedRate` and `clearSpeedRate` are here only when every site where the game sets Link's
    /// controller's speed is placed: with three of the four (or one) the feature is absent, as some of his movement
    /// would go unscaled; with all four it is here (Link's fields are this game's, `player::features`).
    #[test]
    fn links_speed_rate_needs_all_four_speed_sites() {
        let here = |name| named(name, FeatureKind::Function, false, Drawn::default());
        for name in ["player.setSpeedRate", "player.clearSpeedRate"] {
            assert!(with_placed(|_| true, || here(name)), "{name}: all four placed");
            assert!(!with_placed(|s| s != "player.speedSetComponent", || here(name)), "{name}: three of four");
            assert!(!with_placed(|s| s == "player.speedMove", || here(name)), "{name}: one of four");
            assert!(!with_placed(|_| false, || here(name)), "{name}: none");
        }
        // (Movement speed's own sites are the same four: a build placing all of them has both)
        assert!(with_placed(|s| SPEED_SITES.contains(&s), || here("player.setSpeedRate")));
        // (his gait is classed at the same sites against the build's speeds: all four, and the build whose speeds are
        //  known; his speeds need no site)
        host_sys::fake::set_build("t", game_core::layout::debug::SPEEDS_BUILD);
        let field = |name| named(name, FeatureKind::Field, false, Drawn::default());
        assert!(with_placed(|_| true, || field("player.state.gait")), "all four placed, the build's speeds known");
        assert!(!with_placed(|s| s != "player.speedSet", || field("player.state.gait")), "three of four");
        assert!(with_placed(|_| false, || here("player.speeds")), "no site needed");
        host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert!(!with_placed(|_| true, || field("player.state.gait")), "another build");
        assert!(!here("player.speeds"), "another build");
    }

    /// The camera's two switches are here only with every one of their sites placed.
    #[test]
    fn the_cameras_switches_need_every_site_of_theirs() {
        thread_local! {
            static GONE: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
        }
        host_sys::fake::set_build("t", game_core::layout::queries::BUILD);
        game_core::locations::fake::set_for_build(game_core::layout::queries::BUILD);
        for name in ["camera.setAutoTurn", "camera.setLockOnMode"] {
            let here = || named(name, FeatureKind::Function, false, Drawn::default());
            assert!(with_placed(|_| true, here), "{name}: all placed");
            assert!(!with_placed(|_| false, here), "{name}: none");
            for gone in sites_of(name) {
                GONE.set(gone);
                assert!(!with_placed(|s| s != GONE.get(), here), "{name}: without {gone}");
            }
        }
    }

    #[test]
    fn the_hosts_own_services_are_always_here_and_preview_ones_absent() {
        assert_eq!(host_own("log.info"), Some(true));
        assert_eq!(host_own("files.textSync"), Some(true));
        assert_eq!(host_own("content.flag.saved"), Some(false));
        // (a field of a record a storage function lists: one of the schema's features, and here, so `has()` and a
        //  manifest's `requires` find it)
        let play_time = "storage.saves.slots.playTime";
        assert!(present(false, Drawn::default()).iter().any(|n| n == play_time), "a slot's play time");
        assert_eq!(host_own("gfx.textures"), Some(true), "texture packs and recipes");
        assert_eq!(host_own("audio.duck"), None);
        assert_eq!(host_own("actors.list"), None);
        assert!(PREVIEW_ABSENT.contains(&"game.textShown"));
        // (the rays, run in the game: here when the build has the query and its step sites, which the stand-in has not)
        assert!(!PREVIEW_ABSENT.contains(&"world.ray"));
        assert!(!named("world.ray", FeatureKind::Function, false, Drawn::default()));
        assert!(!named("world.rayAll", FeatureKind::Function, false, Drawn::default()));
    }

    /// The map hold is served only once the start knows its mods, after a manifest's `requires` is checked: a mod that
    /// requires it is met by a build that can serve it, and `has()` is asked again each time, for a rebuild may give
    /// the game its own files back.
    #[test]
    fn a_manifest_may_require_the_map_hold_the_start_has_not_served_yet() {
        let required = || present(false, Drawn::default()).iter().any(|n| n == HOLD_MAP);
        assert!(!required(), "a build without the game's flags");
        host_sys::fake::set_build("", game_core::layout::queries::BUILD);
        game_core::locations::fake::set_for_build(game_core::layout::queries::BUILD);
        assert!(required(), "the supported build");
        assert!(fixed().live.get(Feature::by_name(HOLD_MAP).unwrap()), "asked each time");
    }

    /// What the renderer does not draw in this build is absent, so `has()` says so and the calls throw
    /// NotAvailableError rather than wait for ever: a mod's shader effects, the world layer, the permission prompt.
    /// A member whose hook sites the build's site table does not place is absent, whatever functions the build has:
    /// the stand-in's build has no site table.
    #[test]
    fn a_member_whose_sites_are_not_placed_is_absent() {
        host_sys::fake::reset();
        host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert_eq!(sites_of("rules.heals.add"), ["rules.heal"]);
        assert_eq!(sites_of("actors.setLife"), ["actors.write"]);
        // (Link's defeat is made at the actors' write site, as actors.damage is)
        assert_eq!(sites_of("player.kill"), ["actors.write"]);
        // (Link's air peak: the reset is made at the actors' write site; the read needs none of these)
        assert_eq!(sites_of("player.resetAirPeak"), ["actors.write"]);
        assert!(sites_of("player.state.airPeakY").is_empty());
        // (Link's speed rate: the sites where the game sets his controller's speed, Movement speed's; all four needed,
        //  a build placing some of them has the feature absent)
        assert_eq!(sites_of("player.setSpeedRate"), SPEED_SITES);
        assert_eq!(sites_of("player.clearSpeedRate"), SPEED_SITES);
        // (Link's preferred lock-on target: the attention system's pick)
        assert_eq!(sites_of("player.preferTarget"), ["player.lockOnPick"]);
        assert_eq!(sites_of("player.clearPreferredTarget"), ["player.lockOnPick"]);
        assert_eq!(
            sites_of("player.setAttentionScoring"),
            [
                "player.attentionScoreWeight",
                "player.attentionRange",
                "player.attentionRangeOther",
                "player.attentionBroadRange",
                "player.attentionCone",
                "player.attentionConeOther",
                "player.attentionScreen",
                "player.attentionScreenOther",
            ]
        );
        assert_eq!(
            sites_of("player.clearAttentionScoring"),
            [
                "player.attentionScoreWeight",
                "player.attentionRange",
                "player.attentionRangeOther",
                "player.attentionBroadRange",
                "player.attentionCone",
                "player.attentionConeOther",
                "player.attentionScreen",
                "player.attentionScreenOther",
            ]
        );
        // (his roll: the game's question's three sites, its start, its pace and its turn; its rate, as any animation's)
        assert_eq!(sites_of("player.roll").len(), 6);
        assert_eq!(sites_of("player.setRollRate"), ["actors.animAdvance"]);
        assert_eq!(sites_of("player.clearRollRate"), ["actors.animAdvance"]);
        assert!(sites_of("actors.spawn").is_empty() && sites_of("log.info").is_empty());
        // (a blocked hit is told from the game's guard function alone, not the actors' update)
        assert_eq!(sites_of("actors.guarded"), ["actors.guard"]);
        for name in [
            "rules.heals",
            "rules.damageTaken.add",
            "actors.setLife",
            "actors.list",
            "items.grant",
            "player.kill",
            "player.resetAirPeak",
            "player.setSpeedRate",
            "player.preferTarget",
            "player.setAttentionScoring",
        ] {
            assert!(!named(name, FeatureKind::Function, false, Drawn::default()), "{name}");
        }
        assert!(!named("actors.guarded", FeatureKind::Event, false, Drawn::default()), "no guard site placed");
    }

    /// The lock-on cursor's hide (`setHudVisibility("lockOn", ...)`) is here only where the build places its two sites, the
    /// UI's own prefix notwithstanding.
    #[test]
    fn the_lock_on_cursor_is_here_with_its_sites() {
        assert_eq!(sites_of("ui.hud.lockOn"), ["hud.lockOnHidden", "hud.screenUpdate"]);
        let kind = Feature::ALL.iter().find(|f| f.name() == "ui.hud.lockOn").expect("the schema's feature").kind();
        host_sys::fake::reset();
        host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert!(!named("ui.hud.lockOn", kind, false, Drawn::default()), "no site placed");
        host_sys::fake::set_build("t", game_core::layout::queries::BUILD);
        assert!(named("ui.hud.lockOn", kind, false, Drawn::default()), "the build places it");
        host_sys::fake::set_build("", "");
    }

    /// `content.particleLimit` is here where the build places every site it needs: without one the patches alone would
    /// raise a limit the game's other lists still hold.
    #[test]
    fn the_particle_limit_is_here_with_its_sites() {
        let name = "content.particleLimit";
        let kind = Feature::ALL.iter().find(|f| f.name() == name).expect("the schema's feature").kind();
        host_sys::fake::reset();
        host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert!(!named(name, kind, false, Drawn::default()), "no site placed");
        assert!(named("content.patch", kind, false, Drawn::default()), "a patch needs none");
        host_sys::fake::set_build("t", game_core::layout::queries::BUILD);
        assert!(named(name, kind, false, Drawn::default()), "the build places it");
        host_sys::fake::set_build("", "");
    }

    /// `gfx.setPost` is here where the build places every site of the screen effects and names what picks their programs.
    #[test]
    fn the_screen_effects_are_here_with_their_sites() {
        let name = "gfx.setPost";
        assert_eq!(sites_of(name), game_core::postfx::SITES);
        let kind = Feature::ALL.iter().find(|f| f.name() == name).expect("the schema's feature").kind();
        let build = game_core::layout::queries::BUILD;
        host_sys::fake::reset();
        game_core::locations::fake::set_for_build(build);
        host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
        assert!(!named(name, kind, false, Drawn::default()), "no site placed");
        host_sys::fake::set_build("t", build);
        assert!(named(name, kind, false, Drawn::default()), "the build places them");
        game_core::locations::fake::reset();
        assert!(!named(name, kind, false, Drawn::default()), "the programs' picker not named");
        host_sys::fake::set_build("", "");
    }

    /// `gfx.particles` is here where the build places the effect links' two sites, gfx's own prefix notwithstanding.
    #[test]
    fn the_particle_rules_are_here_with_their_site() {
        for name in ["gfx.particles", "gfx.particles.replace", "gfx.particles.hide"] {
            assert_eq!(sites_of(name), ["particles.name", "particles.id"], "{name}");
            let kind = Feature::ALL.iter().find(|f| f.name() == name).expect("the schema's feature").kind();
            host_sys::fake::reset();
            host_sys::fake::set_build("t", "00112233445566778899aabbccddeeff00112233");
            assert!(!named(name, kind, false, Drawn::default()), "{name}: no site placed");
            host_sys::fake::set_build("t", game_core::layout::queries::BUILD);
            assert!(named(name, kind, false, Drawn::default()), "{name}: the build places it");
        }
        host_sys::fake::set_build("", "");
    }

    /// `longshot/map` and `longshot/navi` are absent where the build places no map site (the stand-in's), and here
    /// whatever it places once a stand-in draws the map screens (`mod test`'s fake map).
    #[test]
    fn the_map_is_here_with_its_sites_or_a_stand_in() {
        assert_eq!(sites_of("map.layer"), MAP_LAYER_SITES);
        assert_eq!(sites_of("map.override"), MAP_OVERRIDE_SITES);
        assert_eq!(sites_of("map.cursor.enable"), MAP_SITES);
        assert_eq!(sites_of("ui.surface.map"), MAP_SITES);
        assert_eq!(sites_of("ui.surface.minimap"), MAP_SITES);
        assert_eq!(sites_of("navi.say"), ["navi.voiceTick"]);
        assert!(sites_of("navi.lines").is_empty() && sites_of("mapper").is_empty());
        for name in [
            "map",
            "map.layer",
            "map.layer.file",
            "map.cursor",
            "map.changed",
            "navi.say",
            "ui.surface.map",
            "ui.surface.minimap",
        ] {
            let kind = Feature::ALL.iter().find(|f| f.name() == name).unwrap_or_else(|| panic!("{name}")).kind();
            assert!(!named(name, kind, false, Drawn::default()), "{name}: no site, no engine");
            assert!(named(name, kind, false, Drawn { map: true, ..Drawn::default() }), "{name}: a stand-in");
        }
        assert!(!named("actors.list", FeatureKind::Function, false, Drawn { map: true, ..Drawn::default() }));
    }

    #[test]
    fn late_name_is_a_manifest_requirement() {
        let name = "content.item.lateName";
        assert!(present(false, Drawn::default()).iter().any(|n| n == name), "missing content.item.lateName");
        assert!(is_stage_declaration(name));
    }

    #[test]
    fn a_placements_bakeable_is_a_feature_a_mod_can_ask_for() {
        // (a build without it refuses the field, and with it the mod's whole content)
        let name = "content.place.bakeable";
        assert!(present(false, Drawn::default()).iter().any(|n| n == name), "missing {name}");
        assert!(is_stage_declaration(name));
    }

    #[test]
    fn a_changed_actors_sounds_are_a_feature_a_mod_can_ask_for() {
        // (a mod falls back to its SLink's UserName in a build without it)
        let name = "content.changeActor.sounds";
        assert!(present(false, Drawn::default()).iter().any(|n| n == name), "missing {name}");
        assert!(is_stage_declaration(name));
    }

    #[test]
    fn a_flow_patchs_actor_keys_are_a_manifest_requirement() {
        let name = "content.patch.flowActor";
        assert!(present(false, Drawn::default()).iter().any(|n| n == name), "a patches/ file's too, with no script");
        assert!(is_stage_declaration(name));
    }

    #[test]
    fn a_flow_patchs_new_ops_and_a_patchs_from_are_manifest_requirements() {
        // (a Longshot before them refuses the whole patch file and still loads the mod: #4528 review 8871)
        for name in ["content.patch.flowCalls", "content.patch.from", content::binpatch::FEATURE] {
            assert!(present(false, Drawn::default()).iter().any(|n| n == name), "{name}: a mod file's too");
            assert!(is_stage_declaration(name), "{name}");
        }
    }

    #[test]
    fn a_new_items_flags_are_a_manifest_requirement() {
        // (a Longshot before it refuses a patch file with the op, and its pouch refuses a content.item)
        let name = "content.patch.flagItem";
        assert!(present(false, Drawn::default()).iter().any(|n| n == name), "a patches/ file's too, with no script");
        assert!(is_stage_declaration(name));
    }

    /// A mod whose settings page needs a launcher's layout (`group`, `developer`, `experimental`) names it in `requires`:
    /// every build that reads those fields has it, whatever the game placed.
    #[test]
    fn a_settings_layout_is_a_manifest_requirement() {
        let name = "settings.get.layout";
        assert!(present(false, Drawn::default()).iter().any(|n| n == name), "missing {name}");
    }

    /// A mod whose rows a preset setting greys (`presetValues`) names it in `requires`.
    #[test]
    fn preset_values_are_a_manifest_requirement() {
        let name = "settings.get.presetValues";
        assert!(present(false, Drawn::default()).iter().any(|n| n == name), "missing {name}");
    }

    /// A mod whose setting chooses its ExeFS patches names it in `requires`: a Longshot before it applies none of them.
    #[test]
    fn a_choice_of_patches_is_a_manifest_requirement() {
        let name = "exefs.choice";
        assert!(present(false, Drawn::default()).iter().any(|n| n == name), "missing {name}");
    }

    /// A flow patch's vector param (`[x, y, z]`: the game's `WorldPos`, `PosOffset`) is a feature of `patch`, so a mod
    /// asks for it before giving one (an older Longshot refuses the patch whole).
    #[test]
    fn a_flow_patchs_vector_param_is_a_feature() {
        let name = "content.patch.vector";
        assert!(Feature::ALL.iter().any(|f| f.name() == name), "{name} is not a feature");
        assert!(present(false, Drawn::default()).iter().any(|n| n == name), "{name}: the game runs the stage");
    }

    /// A flow patch's `case` op is a feature of `patch`, so a mod asks for it before giving one (an older Longshot refuses
    /// the patch whole).
    #[test]
    fn a_flow_patchs_case_op_is_a_feature() {
        let name = "content.patch.flowCase";
        assert!(Feature::ALL.iter().any(|f| f.name() == name), "{name} is not a feature");
        assert!(present(false, Drawn::default()).iter().any(|n| n == name), "{name}: the game runs the stage");
    }

    #[test]
    fn a_content_declaration_is_absent_until_a_stage_begins() {
        assert!(is_stage_declaration("content.item") && is_stage_declaration("content.patch"));
        assert!(!is_stage_declaration("content.read") && !is_stage_declaration("content.read.row"));
        assert!(present(false, Drawn::default()).iter().any(|n| n == "content.item"), "the game runs the stage");
        let services = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let item = Feature::ALL.iter().find(|f| f.name() == "content.item").unwrap();
        assert!(!services.feature(*item), "no stage began");
        let id = crate::call::ModId::new("me/a");
        services.content_added(&id, content::plan::Content::new("me/a", "en"));
        assert!(services.feature(*item), "a stage's declarations were added");
    }

    /// Every feature's kept answer is the one asked afresh, across each change of its inputs: the removed features, the
    /// previews, the hosts (what the renderer draws, the map's stand-in), a content stage, the game's build and its
    /// sites' placement.
    #[test]
    fn kept_answers_are_the_ones_asked_afresh() {
        assert!(Feature::ALL.iter().enumerate().all(|(i, f)| *f as usize == i), "a feature's bit is its place");
        host_sys::fake::reset();
        let services = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        let check = |what: &str| {
            let fresh: Vec<bool> = Feature::ALL
                .iter()
                .map(|f| (!fixed().stage.get(*f) || services.content_staged()) && services.asked().has(*f))
                .collect();
            for (f, want) in Feature::ALL.iter().zip(fresh) {
                assert_eq!(services.feature(*f), want, "{}: {what}", f.name());
            }
        };
        let log = Feature::ALL.iter().copied().find(|f| f.name() == "log.info").unwrap();
        check("at the start");
        assert!(services.feature(log));
        services.set_removed_features(vec!["log".into(), "actors".into()]);
        check("features removed");
        assert!(!services.feature(log), "a removed namespace's member");
        services.set_previews_on(vec!["game.textShown".into()]);
        check("a preview on");
        let drawn = Drawn { map: true, world: true, effects: true, ..Drawn::default() };
        services.set_hosts(super::super::host::Hosts { drawn, ..Default::default() });
        check("what the renderer draws");
        services.content_added(&crate::call::ModId::new("me/a"), content::plan::Content::new("me/a", "en"));
        check("a content stage");
        // (a fake game whose build changes: every site of the build placed, its features with them)
        host_sys::fake::set_build("t", game_core::layout::queries::BUILD);
        services.features_changed();
        check("a build with a site table");
        with_placed(
            |s| s != "player.speedMove",
            || {
                services.features_changed();
                check("one site not placed");
            },
        );
        services.set_removed_features(Vec::new());
        check("nothing removed");
        assert!(services.feature(log));
    }

    /// What a host's renderer does not draw (`Drawn::default()`: the tests' services) is absent, so `has()` says so and
    /// the calls throw NotAvailableError rather than wait for ever. The game's own renderer draws the prompt
    /// (`longshot-game`'s `hosts::drawn`).
    #[test]
    fn what_no_renderer_draws_is_absent() {
        let services = Services::for_tests(std::sync::Arc::new(crate::disk::MemDisk::new()));
        for name in ["gfx.effect", "gfx.outputEffect", "gfx.world", "permissions.request"] {
            let f = Feature::ALL.iter().find(|f| f.name() == name).unwrap_or_else(|| panic!("{name} is a feature"));
            assert!(!services.feature(*f), "{name}");
        }
        let log = Feature::ALL.iter().find(|f| f.name() == "log").unwrap();
        assert!(services.feature(*log));
    }

    /// A renderer that draws the world layer's shapes but not its models has `gfx.world` and not `gfx.model` or
    /// `gfx.world.model`; one that draws both has all three.
    #[test]
    fn models_are_there_only_where_the_renderer_draws_them() {
        let names = |drawn: Drawn| {
            let p = present(false, drawn);
            ["gfx.world", "gfx.world.line", "gfx.model", "gfx.world.model"].map(|n| p.iter().any(|x| x == n))
        };
        assert_eq!(names(Drawn { world: true, ..Drawn::default() }), [true, true, false, false]);
        assert_eq!(names(Drawn { world: true, models: true, ..Drawn::default() }), [true; 4]);
        assert_eq!(names(Drawn { models: true, ..Drawn::default() }), [false; 4]);
    }
}
