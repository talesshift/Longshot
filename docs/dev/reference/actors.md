# Actors

How `longshot/actors` and the actor parts of `longshot/rules` work inside the game: how Longshot sees the game's
actors, what it reads of them, how a mod's writes, lit bombs, answers, attachments and spawns reach the game, and
where the damage, life and scale rules apply. What a mod sees is in the modding docs:
[Actors](../../modding/actors.md) and [Rules](../../modding/rules.md). Everything here was
read from the lifted code of one game build (e0f3ccfa); each feature is offered only where its locations resolve.

| What | Where |
|---|---|
| The API: the list, events, writes, lights, answers, attach, spawn and despawn | `game/crates/api/src/services/actors.rs` |
| The list, its poll and its events; the reads | `game/crates/game-core/src/actors.rs`, `game/crates/game-core/src/actors/list.rs` |
| The fields read and written | `game/crates/game-core/src/layout/actors.rs` |
| The writes and the lights | `game/crates/game-core/src/actors/writes.rs`, `game/crates/game-core/src/actors/lights.rs` |
| The answers to behaviour-tree queries | `game/crates/game-core/src/queries.rs`, `game/crates/game-core/src/layout/queries.rs` |
| Attaching | `game/crates/game-core/src/attach.rs`, `game/crates/game-core/src/layout/attach.rs` |
| Posing and holding still | `game/crates/game-core/src/pose.rs`, `game/crates/game-core/src/layout/pose.rs`; the API's side `game/crates/api/src/services/poses.rs` |
| Spawning and despawning | `game/crates/game-core/src/spawn.rs` |
| The rules: damage, life at spawn, heals, falls, rupees | `game/crates/game-core/src/rules.rs`, `game/crates/game-core/src/layout/rules.rs` |
| The sites | `actors.update`, `actors.write`, `actors.bind`, `actors.hold`, `actors.pose` (and `actors.poseInline`, `actors.poseLoop`, `actors.poseCall`, `actors.poseCallOther`), `actors.lights`, `actors.answers.*`, `rules.*` in `game/sites/sites.toml` |
| The checks | `cargo test -p game-core`, `cargo test -p api` (game-free: the tables, the slots, the rules' arithmetic) |

## The list

Every actor Link meets is a GameActor (the class the game registers by that name; Link is one too), and each frame the
game calls one GameActor method per actor (f_82c3d740) on its job threads. The site `actors.update`, at that method's
entry, records each actor in a lock-free set and calls nothing else. At the acquire phase the main thread's `poll` turns
the set into the list (at most 1,024 actors):

- an actor seen for the first time is **spawned**;
- one not seen for 3 frames that saw actors (`GONE_FRAMES`), or whose class is no longer GameActor, is **removed**;
- one whose life went from above 0 to 0 **died**;
- another actor at a known address (other components, another type or file, or dead and alive again) is the old one
  removed and a new one spawned, with a new generation.

The game's own creation and deletion of actors were not found as sites, so spawned and removed are what the frames
show: an actor the game stops updating (frozen out of range) is removed, and spawns again when it is updated. The events
fire once the list is whole: removed, spawned, died, then the liftables' changes. An actor's handle is its list's
(slot, generation). Nothing runs while nothing watches: the site is off and nothing is read.

Reads are bounded and checked (a name a word, a position finite and within 1e6 m, a rotation a rotation, every pointer
8-aligned), since a deleted or half-built actor's memory may be read: never a crash, at worst a value a frame late.

### The actors' other fields

Each field is where the game's own event queries read it (`layout/actors.rs`). From the actor:

| Field | Where | Found by |
|---|---|---|
| type | the life component's resource name ("Player", "Enemy_Octorok"); with no life component, the actor file's name | QueryActorLife's reads |
| file | the actor file's name at +0x260 ("Obj_Pot_A_01"), read again only when its pointer changes | what a spawn asks for |
| position | three floats at +0x31c, metres | |
| rotation | a 3x3 by rows at +0x328; forward (+z) the third column | QueryActorGetForwardDir |
| scale | three floats at +0x34c | ExecuteActorChangeScale |
| serial | a u32 at +0x458, never reused | |
| life, maximum | the life component (components +0x2b8): pointers at +0x1c10 and +0x1c18 to parameters whose int at +8 is the value, in quarter hearts | QueryActorLife |
| velocity | the main rigid body's (components +0x50, +0x20, +0x190), its +0xe0 | QueryPhysicsGetActorVelocity |
| ground | the character controller's state record, 0 at its +0x10 on the ground | QueryPhysicsCctIsOnGround |
| shown | the model controller's (components +0x260) byte +0xe5 | OneShotSetModelVisible |
| lift, lifter | the liftable component (components +0x2c0): state at +0x2c, valid while bit 0 of +0x28 is set; the lifter a checked link at +0xc0 | QueryLiftableGetLifterLink |
| target | the target component (components +0x418), slot 0, while its state byte is 2 | the game's target queries |
| action | the BSA component (components +0x188): its slot 0's record's verb (one verb stands for an inner one at +0x4c) | |

A checked link is the game's own guard against a reused actor: the serial of the actor it was set to, then an actor
link, which names that actor only while it still has that serial (f_8039ad80). An actor link names an actor through a
handle object whose +0x48 must still be the id and whose +0x40 is the actor, in a state other than 7 to 11 (being torn
down).

A handle kept in a slot is the slot owner's to release (`actors.handleRelease`, f_80b4fa30 with the slot and 1: it
returns a handle in state 9 to the free list, lets go of one in 8 (its actor already cut off) without touching it, and
clears the slot in both; in 7 it still drives the actor's teardown, and it declines 10 and 11). The owned horse manager (OwnedHorseMgr) keeps
a registered horse's copy so at +208 and never releases it once the copy is torn down with its map, while the scene
load's wait for its horses counts such a handle as pending for ever: the core's `owned.horseWait`, at the wait's check
(f_8102dd80), releases the slot of a copy whose handle is in 8 or 9 and marks the copy free (+368 = -1), as the manager's own reset does
(`game_core::fixes::owned_horse`).

### Lifting and throwing

The liftable component's state numbers are mapped to Longshot's: 2 lifting, 3 carried, 6 thrown, 7 fell, 4 putting
down, 5 put down, 8 putting away, 9 put away; any other number is free. A change between polls is the `lifted`,
`thrown` and `dropped` events. A bomb put back in the bag is not deleted: the game hides it (`shown` false, put away)
and keeps it to use again.

### Link's lock-on

`player.target()` is `game_core::player::target`: the attention system, an object the variable at the named location
`player.attention` holds, keeps what Link is locked on to as an actor link at its +0xb68 (handle +0xb70, id +0xb78,
the id `u32::MAX` when none). An attention sender is "locked on" for the game when that link names its own actor:
QueryAttentionSenderGetCheckIsLockedOn (f_80b52560) tests the id, then the link as `link_actor` does, then compares
ids; QueryAttentionSystemLockOnCursorInfo (f_829d85d0) reads the same object's cursor points. The read is
`rules::link_state` on that link, in copies that never fault (`Reads::Copied`: the system updates on the job threads
and may give records back meanwhile, and on Windows a plain read of a decommitted page would commit it): the id, the
handle, the actor and its serial, then the handle again, so a link caught mid-change, or a handle given to another
actor between the reads, reads as none rather than as the wrong actor. Link's presence check before it (his last
updated actor still his: its vtable and its movement pointing back) is read in copies too (`now_actor_copied`), since a
map change may give his records back within the presence window (the check's other callers, `player.state()`'s
included, keep its bounded reads). It is read at each call, not cached for the
frame, and the API names the actor through the list's `by_address` as the list is then (an actor spawned this frame is
there from its `spawned` event on), so an actor the list does not have reads null. Whether Link locks on to an actor
(distance, angle, an attention client turned off, a client whose files are wrong) is the game's, and only
`player.target()` with the target button held shows it.

Runs (2026-12-08, `dev.py game-tests` from `kokiri-start`, Windows, this PC's NVIDIA GPU): with ZL held by hand on
Saria, `player.target()` named her (`Npc_Kokiri_Saria_Child`) from the frame the game set the link and
the camera's own lock-on flag (bit 0x1000 of the halfword at +0x250 of the object at 0x84e40c08, what
QueryGenericIsGameCameraLockOn tests) came on, and null from the frame both went off, twice in a run and again in a
second run. Not an actor's attention sender's own state: every actor with a prompt has one (hearts and rupees too,
valid with a client), so it says nothing about Z-targeting alone and is not read.

With ZL held by hand on a Peahat larva in Hyrule Field (from `market-entrance`, on the copied presence check) while
Link walked away from it, twice: the lock-on held while the distance grew (read every 2 s, last 8.6 m and 11.7 m),
then the game dropped it, and `player.target()` and `player.attention()` both read null from the same frame.
Killed with the Kokiri Sword while locked on, twice: in the frame the larva's life read 0, Navi's attention read null
and `player.target()` still named it (life 0); from the next frame it read null too, and the actor left the list
about 110 frames later.

### Link's lock-on blocked

`player.blockLockOn()` is `game_core::player::lock_on_link_update`, made by Link's own update (the site `player.update`,
on his job thread, as [the writes](#writes) are: never from the main thread) while the main thread has published at the
frame's serial point, after the update listeners (`services.lock_on`, `game_core::player::hold_lock_on_block`), that a
running mod holding `state.write` has a block. It does what the game's BT action OneShotSetTimerInvalidAttentionLockOn
(f_8295dea0) does to an actor's attention component, and in the same place, inside the actor's update, for Link's: the
component is the one f_80992d40 answers (the actor's components at +0x270, its +0x158), taken only when its vtable is
the named location `player.attentionClass` and its actor (+0x18) is Link. The candidates (count +0x78, an array of nodes
+0x80, a free list +0x88) are emptied by the named function `player.attentionClear` (f_82de62e0), which takes the list's
own mutex (+0x98); the core calls it in each of his updates while the block holds, and the function reads the count
itself under that mutex. Then the lock-on invalid timer: +0x180 and +0x184 the seconds (`LOCK_ON_BLOCK_SECS`,
0.501953125, set again in each of his updates), +0x188 -1.0, as the BT action writes them; a longer time the game set
itself (+0x184 another number, the timer above the block's) is left to run. A time of the game's own that the block's
replaces (shorter, or a longer one once counted down below it) is kept apart with its +0x184, less what the game counts
off the block's timer from one update to the next; a time the game sets while the block holds replaces the one kept,
as its write would with no block. While the timer is above about 1e-7 the component's registration (its
vtable slot 0x88, f_82de63f0) leaves it out of the system's active receivers, so nothing is picked for it. The release,
when +0x184 still holds the block's time and the timer is at most it, writes back what is left of the game's own
time kept apart (with its own +0x184), else 0 (a timer the game set itself after the block's last update, another
number, is left to run out): a block never cuts the game's own time short. The block's
time is half a second and a 512th, exactly an `f32`, so that it tells the block's timer from the game's: the trees' own
times were not read, and a round 0.5 could be one of them. A block released while Link is absent (a pause, a load: no
update of his) is given back at his next update. Where the game counts the timer down was not found; the release does
not wait for it. A frame longer than the block's time (a hitch past half a second) could let the timer run out for a
frame if the game counts it down by the frame's real time: a press of the button in that frame alone would lock on (not
seen).

Runs (2026-12-15, `dev.py game-tests` from `kokiri-start`, Windows, this PC's NVIDIA GPU, the block made in Link's
update as above; Link moved 2.5 m from the
game's own Saria by the mod, as spawned copies of her have no attention client, then turned with a stick tap until
Navi attended her): with no block, ZL locked on to her in 5 frames (body animation `LockOnWait`). With a block taken
before the press and ZL held 90 frames: never locked on, Navi's attention null every frame, the same `LockOnWait`
stance. Released with ZL still held: no lock-on within 60 frames (the game locks on at a press, so this is its own
behaviour); a fresh press after it locked on. A block taken while locked on ended the lock-on in the next frame. A
press in the frame after a release locked on in 5 frames, as with no block. From `castle-gate` with nothing to lock
on to: ZL gave `Wait` then `LockOnWait` with and without a block. No fault in any run.

On enemies and across a map change (2026-12-16, run 20261216-012516, and again on the rebased code in
20261216-015328): a test mod took a block at its start, as Kokiri Forest loaded, and took Link Inside the Deku Tree with
it through the game's own map change, then set him 5 m from three Deku Babas (two of the room's, one it spawned beside
them), still facing as he arrived. ZL held 90 frames there: no lock-on, Navi's attention null every frame. After the
release, in the same pose, a fresh press locked on to a Deku Baba in 5 frames; then (Link turned toward them by the mod
meanwhile) a block taken while locked on to it ended the lock-on in the next frame; 10 frames on, still no target and
Navi attended nothing. No fault. Not seen: Linux.

### Link's roll

**The question.** f_8081c350 is the one the game asks before Link rolls ("does he roll now?": x0 the actor, w1 locked on,
w2 the button taken as pressed, w3 the prompt and his hands left out), from each of his actions that a roll may follow.
In order: the roll's button, its cooldown after a hop (player object +5884), the prompt beside him (+6224), his hands
(his components' +0x2c8, its +0x2b0, 0 when free), then his lock-on, his sword and the stick (past 0.95). `player.roll`
answers it for a request at three `jump` sites (`game_core::roll`): `player.rollButton` past the button to the cooldown,
`player.rollPrompt` past the prompt, `player.rollStart` past the lock-on, the sword and the stick to the game's own yes.
The cooldown and his hands are still the game's code between them. The first site's answer is kept for the other two, so
one question is never answered in part; a question with w2 or w3 set is another's (a landing's) and is left alone.

**The roll.** f_80950710 begins it: with the lock-on byte of its record (+33) set it takes no heading from the stick, so
`player.rollEnter` clears the byte and jumps past the stick's yaw with its own in s0. f_80953e80 makes the pace from how
far the stick is pushed (s8), 1 for a mod's roll (`player.rollStick`): a released stick would give none. f_809534a0 turns
the roll toward the stick; `player.rollTurn` leaves a roll with a direction as it is, where a locked-on roll goes.
f_80950710 and f_809534a0 serve another actor's roll too, so each site checks that the actor is Link.

**Threads.** The main thread asks (`roll::ask`) and gives up (`roll::give_up`); the rest is made on the job thread that
updates Link, in his update (`roll::link_update`, from the site `player.update`) and at the sites, so a request cannot
end between two sites of one question, and a mod is never told no of a roll that then comes. The main thread ends a
request itself only once Link is not updated (a pause, a load), and one the game agreed to only once he is left behind
(a load, the title): after a pause its roll may still begin. The six sites change the game's
outcome on a worker thread, so their callbacks are the engine's own, always there; with no request and no mod's roll
under way each reads one flag, as his update does. A pause in the middle of a mod's roll leaves it a mod's.

**`rolling`** is his action's verb (his BSA component's slot 0, as `actors.info`'s `behaviour` reads it) being `Rolling`,
99 in build e0f3ccfa. **The rate** (`anim::set_roll_rate`) is in the table of the held animation speeds, which the site
`actors.animAdvance` reads: while his verb is `Rolling`, the speeds of his body's four layers (player object +4060 to
+4072: slots of his controller) are multiplied after the game put them back to 1. The roll moves him by the lower body's
root motion, which that speed scales, so nothing of his movement is written. A layer the game holds below 0.1 is left,
and no product goes below it: the game puts back only speeds of 0.1 and more.

### Link's preferred lock-on target

`player.preferTarget(actor)` picks among the game's own candidates where the game picks. The attention system's update
(the named location `player.attentionUpdate`, f_8022ffc0, on the job threads) looks at Link's attention component (the
same component as above) once a frame: while its state (+0x108, its low bit aside) is 2, the target button held, it
takes the list's mutex (+0x98), reads the count (+0x78) and the first node of the array (+0x80), lets the mutex go, and
sets the system's lock-on link (+0xb68) to the actor that node's record names (+0x8); with no candidate, or another
state, it clears the link (f_8022b6f0). So the target is picked again in every frame the button is held, from the
list's first node, and a lock-on that stands moves when that node changes.

The site `player.lockOnPick` is an inline table rule there (`lock_on_pick`, [hook sites](hooks.md)), at the load of
the first node, before the unlock: `hos_lock_on_pick(table, component, node)` answers the node to take, in the X
register (its whole 64 bits). `game_core::player::site_pick` looks through the candidates, still under the game's own
mutex, for the table's entries in order (an actor and its serial, `crate::layout::actors::SERIAL`, so an actor whose
memory holds another since is not taken), and answers the first one's node, or the game's node when none is there, no
table is published or the list is unreadable. It writes no game memory: the game sets the link from the node as
always. The table is `game_core::player::prefer_target`'s, published by the main thread at the frame's serial point
(`services.lock_on`) from every running mod's preferred actor that holds `state.write`, in the mods' load order, only
when it changed; the counts (reached, a candidate found, a node other than the game's) are the site's own.

What the candidates are is the game's: a node a candidate the component's registration (on the job threads) adds.
At a press they were every actor near enough in front of Link; while the lock-on held they narrowed to what was in
front of him: the target he had faced since the press (once with the other still a candidate about 60 frames), or, a
few frames after a swap to an actor beside him, the one he still faced, though not the target (the lock-on went back
to it, the other still preferred). So a held lock-on moves to a preferred actor only while the list holds it, and may
not stay there.

Runs (2026-12-15, `dev.py game-tests` from `kokiri-start`, Windows, this PC's NVIDIA GPU; Link taken Inside the Deku
Tree by `world.travel` and set 5 m to the side of two of its Deku Babas, about 6 m apart, on their floor): with
nothing preferred the button locked on to the one he faced, twice; with the other preferred, a press locked on to the
other, twice. Held on the other, the first preferred: the lock-on moved in the next frame and stayed 60 frames.
Preferred back: it moved for 1 to 4 frames, then the game's list held the first alone and the lock-on went back to it.
Held on the game's own pick, the other preferred 30 frames after the press: the list held the target alone, and the
lock-on stayed. Nothing preferred, and an actor that was no candidate (82 m away) preferred: the game's own pick. A
log of the list each frame (a diagnostic, not kept) showed 2 nodes at the press and while the other stood in front of
him, then 1. No fault.

Three candidates (2026-12-16, the same way; Link 5 m from three Deku Babas Inside the Deku Tree, 6.4 m apart, turned to
face them): each preferred in turn at a fresh press was locked on to, all three; held, each preferred in turn for 30
frames was the target from the next frame, all 30; cleared while held, the game's own pick from the next frame. Placed
6 m away with the third at 45 degrees to his facing, that one was never locked on to, preferred or not: not among the
game's candidates. No fault. Not seen: Linux.

### Link's attention direction

`player.setAttentionDirection(yaw)` and `player.clearAttentionDirection()` override the horizontal forward direction Link's
attention system uses to filter his candidate cone and rank candidates (both Navi's pre-target and Z-targeting priority),
via three worker-thread engine sites in build `e0f3ccfa`:

- `player.attentionBasis` (`f_807a9600` + `0xb04`) and `player.attentionBasisOther` (`f_807a9600` + `0x1af4`), inside the
  `[x26 + 16] == 1` receiver-owned cone branch: when `x24` is Link's actor (`game_core::player::actor()`), replaces
  the rotation columns of `v0..v2` with the horizontal basis for `(sin yaw, cos yaw)` while preserving Link's position
  in lane 3. Actor-owned zones (chests, signs, NPCs) take the other branch and keep their own facing.
- `player.attentionScore` (`f_807a9200` + `0x138`): when `x19` is Link's actor, replaces `s0` (`forward.x`) and `s2`
  (`forward.z`) before the priority score's 2D angle calculation.

The main thread publishes the winning yaw in load order at `services.lock_on` into an `AtomicBool` + packed `AtomicU64`
(`game_core::player::set_attention_direction`), checking both running state and `Permission::StateWrite` each frame, so
revoking `state.write` immediately drops the override and the worker sites take one atomic load when idle.

### What Navi attends to

`player.attention()` is `game_core::player::attention`, read as the game's QueryNaviGetAttentionActorLink
(f_82a8c810) and QueryNaviAttentionType (f_82a8b6e0) read it. Both find Navi through f_80ccf800: the object the
variable at the named location `player.naviOwner` holds, its +0x1f0 a parts table (count +0x50, array +0x58), the part
at index 34 when the count is above it and the part's vtable's slot 0 is the named function `player.naviClass` (the
game's own class test). In that part, +0xa68 is an actor link to what she attends to (the next two links, +0xa80 and
+0xa98, are not read: +0xa80 kept the last one after she left it). The kind is the u32 at +0xb48 while her mode (the
u32 at +0x1084) is 4, the mode otherwise, as QueryNaviAttentionType answers. The walk and the link are read as the
lock-on's are (copies, `link_state`, at each call); the kind is read after the link, so when she turns to another
actor between the two reads the kind may be the new one's for a frame. f_80ccf800's first test (the owner's
+0x430 object's +0x18 against a value it asks for, and a flag at the owner's +0x490, answering no part) is not
repeated, and what it guards is not known yet.

Runs (2026-12-08, the same set-up): Link walked by hand, without the target button, near Kokiri 005 and 012, Saria and
a sign: the link named each as he came near, and emptied as he went away; the kind read 1 on the Kokiri and Saria, 2
on the sign, 0 with none; the mode stayed 4. ZL then locked on (the lock-on link above) to the actor the link named.
Navi's colour did not change with the kind: she turned red only while locked on. In Hyrule Field (from
`market-entrance`), on the revised reads: the kind read 3 on Peahat larvae; ZL switched the lock-on between two of
them, and Navi's link with it, in the same frames; letting go ended the lock-on while she still attended to the larva,
and walking away ended her attention. In a short cutscene just after a lock-on her mode read 0 (so the kind read 0)
while her link still named the larva; back in play it read 4 and the kind 3 again.

## Writes

A write is never made from the main thread: the actor's update runs on the game's job threads through the acquire
phase, so a store from there would race it. The main thread queues the frame's writes (at most 256) and publishes them
as one table, `actors.writes`; the site `actors.write`, at the entry of GameActor's per-frame method, finds the actor
in it and makes the write on the thread about to update it, before anything of that frame's update.

- life: the life parameter, by compare-and-swap (as the game writes it), held to the maximum;
- position, rotation, velocity: the character controller's own methods (its vtable +0xe8, +0x110, +0x78); an actor
  without a controller has its main rigid body's transform or velocity set instead;
- an exact position (`setPosition`'s `exact`): the actor's own direct set (`SeqOneShotSetPlayerPos`'s, the location
  `actors.setPositionDirect`, called with 0): its world matrix as a pending warp, its body and its controller at once,
  no sweep and its velocity kept; the actor's position shows it from its second update on;
- shown: the model controller's byte and its change bit 0x800, as OneShotSetModelVisible sets them;
- a hit: a one-shot internal hit (type 9) registered with the life component's internal damage calculator, which the
  life apply later in the update makes, with the game's own death processing. The calculator holds the hit at +0x18
  until the life apply takes it (and puts it back to 0); a pause between the two holds it. The life apply takes its
  hit from elsewhere (a held hit with 0 written there still took Link's life), so the word is only read. A stopped
  mod's `player.kill` hit still held there is refused when the life apply makes it, at `player.lifeHit` (by its life
  component and its amount), as heart protection refuses a hit;
- Link's air peak (`player.resetAirPeak`, his address only): his y into his player object's fall start (+0x18d4 and
  +0x18ec) and the life component's air peak (+0x1898), the highest y since he stood, which his update then grows or
  resets ([game-events.md](game-events.md#links-air-peak)). A write of its own, as a hit is, at both queues (the API's
  frame list and the pending table): never merged with another field, so a move that cannot be made does not hold it
  back, and it never joins an entry a table published before it holds (a site could take that entry without it). All
  three destinations are checked before the first store.
- a sound (`actors.playSound`, a listed actor only): one of the actor's own sound events played by the game's play by
  name (the location `actors.soundPlay`), in mode 1 (the sound user's event alone), with the actor's sound object
  (components +0x68) and a cell on the site's stack holding the event's own key text, the 16-byte handle it fills
  below that (x8). The write carries the text's pointer and the event's index, both read from the live table on the
  main thread; the site plays only when that index of the table it reads still holds that pointer, so no mod string
  ever reaches the game. A write of its own, as a hit is: each play its own entry, never merged.

**An actor's sound events** ([`layout::sounds`](../../../game/crates/game-core/src/layout/sounds.rs), from the play by
name's own search, `f_80460170` in e0f3ccfa): the sound object's user (+0x78) holds at +0x58, then +0x18, a holder of
two tables, its u32 at +0x18 the live one (2 or more: the first). A table is set up when its byte +0xb0 is 1; its
header (+0x08) has the count at +0x08 and its events (+0x28) are 0x30 bytes each, the first word the key's text (the
search compares the texts with `strcmp` through a sorted index at +0x20). `actors.sounds` lists those texts in the
events' order (at most 4,096, each 1 to 127 printable bytes).

A write not taken within 3 frames (`WRITE_FRAMES`: the actor frozen or gone) is dropped. Each pending write has a
ticket, `(epoch << 2) | state`, taken by compare-and-swap, so a site holding an older table never takes a write the main
thread has handed on or dropped, and two sites never take one.

A later setter on the same actor joins its pending entry, one setter entry an actor (`WriteQueue::queue`). One a
published table holds is taken back first: its waiting ticket compare-and-swapped to dropped, as a site takes one, so
no site makes that table's entry without the new field; it is armed again in the next table. One a site took first is
that update's, and the later setter gets an entry and ticket of its own. A joining setter starts the 3 frames again
for the whole entry, the fields already in it too, so a setter never expires before a hit of its frame. Hits and Link's
air peak reset are never joined. In each table an actor's setter comes before its hits; a site that cannot take a
setter writing the life (taken back, handed on, or made already) leaves the actor's hits of that table, so a hit is
made at or after the update that takes the life it was queued after, never before it. It can come at a later update:
when the main thread hands the hit's ticket on to the next table after a site took the setter but before it reached
the hit, the hit goes on in that table. Each hit keeps its own age, so it is made within its three frames or dropped.
A missed setter of other fields holds back no hit, and an air peak reset is made at the update it reaches
(`take_writes`).

## Bombs

Writing a bomb's Shootable component froze its logic. `light(bomb)` instead answers its behaviour tree's
QueryShootableGetState with 2 (lit) for 4 frames (`LIGHT_FRAMES`), so the tree lights the fuse itself and the
countdown and the blast are the game's. The lit actors are a table, `actors.lights` (at most 64); the inline site
`actors.lights`, at the query's store of its answer, answers 2 for an actor in it and the game's own answer for every
other. With nothing published the site is one relaxed load. How long a fuse has left is not read: its likeliest place
(the bomb's chemical burn count) is not confirmed to be the fuse.

## Answers

`actors.answer` answers a question an actor's behaviour tree asks the game, in place of the game's answer, for the
actors its filter names. Each query has a table (at most 4,096 answers: every hook's 32), built whole by the main thread and published
with one exchange; the site of each, an inline table rule just before the query stores its answer, finds the node's
actor (node +8, +8, +0x1f0) and answers the mod's value, the game's for every other actor. No mod code runs on the
game's thread: the table holds what the mods answered at the frame's serial point.

| Query | Function | What the game reads | Site |
|---|---|---|---|
| `isDead`, QueryDeathIsDead | f_808541b0 | the death component's (components +0x1c0) flags +0x20: dead when `flags & 0xe` and `flags & 0x6000 != 0x2000`. An actor with no death component never reaches the store: not answered | `actors.answers.isDead` |
| `isThrown`, QueryLiftableIsThrownState | f_82a6b220 | the liftable active and its state 6. Without a liftable component the output stays false: not answered | `actors.answers.isThrown` |
| `isPutAway`, QueryLiftableIsPutState | f_82a6aeb0 | active and state 8 or 9, through the shared setter on every path (an actor without a liftable too: 0) | `actors.answers.isPutAway` |

Not answered, and why: QueryActorLife sets three outputs through shared setters and works its ratio out again, so no
one store is its answer; QueryLiftableIsBindState stores false itself but answers true through the shared setter on
another path, so one site cannot answer both ways; QueryIsPlayerChild reads a game flag, not its actor.

## Attaching

`actors.attach(child, parent, bone, ...)` uses the game's own model bind, as the behaviour-tree action
OneShotModelBindSetModelBind (f_829108c0) makes it from the child's tree. What was read (`layout/attach.rs`, not run
beyond the one bind below):

- an actor's ModelBind component is components +0x18 (its class's vtable stored by its constructor f_83b3d8a0; a
  subclass is not taken). It keeps the parent as an actor link at +0x70, the bone's name in a buffer at +0x88, the bind
  type at +0x1a0, flags at +0x1a4 and the offset from the bone as a 3x4 matrix at +0x40. Its per-frame calc (vtable
  +0xf8, f_83b3dea0) resolves the bone by name once and gives the child's transform as the bone's world matrix times
  the offset;
- the action builds a request on its stack and hands it to the bind's set, which clears any old bind first;
- the bind types (the request's +0x38) map to Longshot's modes: the bone's position and rotation; position and the turn
  about up only; position only; position and the parent model's rotation; position, rotation and scale; position and
  scale.

Every call is made at the child's own update (the site `actors.bind`, at GameActor's per-frame method, after
`actors.write`), on the thread about to update it. The main thread fills a slot (64 in all) and publishes a table of
asks and clears, a clear before a bind of the same child; the child's update takes a slot by compare-and-swap, calls
the game and stores made or ended. Each slot's state carries a generation, so an old table entry takes nothing of a new
ask. A bind or clear not taken in 30 frames is given up. The bone name is 1 to 63 printable bytes.

Not offered: a bind to several bones (type 5, a list of sub-binds at +0x1a8/+0x1b0: no action of the game builds one,
only an actor's resource data), and a physics joint between two actors (the game's joint needs a heap that lives as long
as it, and what the world does when one of its bodies is deleted was not read). When the game carries a pot it also sets
the pot's own lift state; attach does not.

One game run has made a bind: a pot in Link's hand bone `Weapon_R`, which the game bound, and in the same frame the pot
died (damage not Link's), dropped a rupee and was removed.

## Posing

`actors.pose`, `actors.poseBone`, `actors.setPose` and `actors.clearPose` read and write the bones of an actor's model. What was read
(`layout/pose.rs`), with the code index, a write-watch and a function-hit trace, then run:

- **The skeleton's step.** Once a frame per skeleton, inside its actor's update on the actor's job thread, a method of
  the skeleton makes each bone's world matrix from its parent's and its local transform, in the array's order (a parent
  before its children). At its entry the frame's local transforms are final and no world matrix of the frame is made.
  The site `actors.pose` is an inline table rule there (`skeleton_pose`, x0 the skeleton), `hot`: about 16 skeletons a
  frame in Link's house. A write-watch of the world matrices named only this step as their writer.
- **Five methods.** The step has five sibling methods, one per kind of skeleton, each reading the same skeleton (x0;
  local transforms at +0x18, world matrices at +0x20) and the same flags: the one above (the player's), two short ones
  (one making the bones itself, one through a loop: Navi's, the plants', about three skeletons in four in Link's house)
  and two more with a per-bone callback (not seen run). The same rule is at the entry of each: `actors.pose`,
  `actors.poseInline`, `actors.poseLoop`, `actors.poseCall`, `actors.poseCallOther`. Each reads a bone's scale from its
  local transform under the same pair of flags (the short ones too), so a posed scale applies on each.
- **The skeleton** and its resource, a bone's record and a local transform are laid out as `layout/pose.rs` says: a
  local transform is a flags word, a scale and four rows (the bone's axes in its parent's space, then its translation);
  a pair of flag bits stands for no rotation and translation, another for a scale of 1. A pose written clears the pair
  of what it sets, as the game's own per-bone callback does before it writes a record.
- **Whose skeleton.** The skeleton names its world matrices; so does its actor's model (through the model component).
  The main thread reads the model's pointer for each posed or read actor and keys the table by it; the site reads the
  skeleton's, looks it up (a binary search), and notes the skeleton for the main thread, which reads the bones' names
  and transforms from it. An actor has other skeletons too (what it holds or wears); only its model's is keyed.

The main thread keeps each actor's pose (at most 64 bones; 64 actors posed, held or read) and publishes the table
`actors.poses` when it changes, taken back when nothing is posed or read: with no table the site is one relaxed load.
The site writes each posed bone: `add` turns the bone in its own axes, adds the translation and multiplies the scale;
`set` puts each given part in place. It keeps what it found under its write and what it wrote: a bone the game did not
write again since (no animation moves it) starts from what was found, so an added turn never adds up frame after frame,
and a bone no longer posed is put back while it still holds the site's write (the entry stays until each is put back, so a pose cleared while the actor was held is put back at its next step). A read
(`pose`) puts the actor in the table for 60 frames with no bones, so its next frame finds the skeleton; the skeleton
last found is kept after, so a later read finds it at once.

After the site, the step calls a per-bone callback of the skeleton's for one bone, which makes that bone's world
matrix again (a look-at, by its use): a pose of that bone is then the game's. A read on the main thread sees the
transforms as they are when read: an animated bone as its animation left it, a bone no animation moves as posed.

Run (2026-11-30, one shared run on this PC from `kokiri-start`): `pose(link)` named the bones of his model; `poseBone`
of `Head` (roll 60, scale 1.8) and `Arm_1_L` (pitch 80) turned and grew his head and raised his arm in the screenshot,
and `clearPose` put both back. A later run posed `head`, `armL` and `handR` by their aliases in one
`setPose`, as the screenshot showed, and read back every alias. Navi's skeleton was not found then: it is stepped by another of the five methods (above), hooked since; a later run
read her 22 bones and posed one.

Link's main bones also have aliases of the API's own (`game_core::pose::LINK_ALIASES`, read from his model in
a run), resolved by the API for Link's actor alone.

## Holding an actor still

`actors.freeze` skips an actor's whole update. GameActor's per-frame method (the site `actors.update`'s function) first
rebuilds the actor's frame flags once a frame, then skips the rest of the update when one of them is set. A flag set
from outside the frame is rebuilt away before it is tested, so the site `actors.hold` is right after the rebuild,
before the test (`actor_hold`, an inline table rule, x19 the actor): an actor in the table `actors.holds` gets the
flag, and its update skips the frame. The site `actors.update` and the queued writes and binds at the method's entry
still run: a held actor stays listed and takes its writes.

Everything of the update is skipped: the behaviour tree, the movement, the animation and the skeleton's step (the
world matrices stay those of the last frame it was updated, and it is drawn with them). No smaller switch (the
behaviour alone, the physics alone) was looked for. The held actors are every mod's holds together.

Runs (2026-11-30): a rolling rock of Kokiri Forest held for 2 s kept its place exactly, and rolled on from it when let
go; Navi held for 2 s was drawn in the same place and the same wing pose in two screenshots a second apart, and flew
on when let go.

## Hiding a part of a model

`actors.setMaterialVisible` hides one material of an actor's model; `actors.materials` reads them. A model's shapes are
cut one a material (Link's: 25 shapes, 25 materials; his hair is one, his face another), so a material is the smallest
part the game itself can hide. `Longshot.exe mod shapes` lists a model's shapes, their materials, vertices, levels of
detail and bones from the player's game files ([tools](../../modding/tools.md#shapes)).

**The game's switch** (read from the lifted code of build e0f3ccfa). An actor's model (its components' +0x08, the
model component; its +0x18, the model) holds its units: a count at +0x20, an array of pointers at +0x28, each to an
entry whose first word is the unit (f_83b3d2f0 walks them so). A unit keeps a bit a material, 32 to a word, in the
array at +0xe8, and a bit a bone at +0xe0. Its class's virtual +0x1c8 (f_835b61f0, the named location
`actors.materialSetVisible`) sets one material's bit (the unit, the index, shown) and, when the bit changed, calls the
unit's change callback at +0x148 with the unit's +0xd8; +0x1d0 reads it. The bone's pair is +0x90 and +0x98. Three
unit classes have the same function in that slot (vtables 0x84b41960, 0x84c28cc8, 0x84c772e0); a unit whose slot holds
anything else is left alone. The unit's material methods +0xd0 (an index by name, through the model file's material
dictionary) and +0xd8 (a name by index) read the model file's FMDL at the unit's +0xd8 → +0x60 → +0x10; the core reads
the names there itself (the FMAT records at the FMDL's +0x38, 0xb0 bytes each, the name at +0x08, the count at +0x6c),
so finding a material by name calls nothing.

The game's gear uses the same bits: an armour's `EquipmentUserParam` lists `HideMaterialGroupNameList`, groups of the
player's materials it covers (a tunic hides the green one's vest and hood, the iron boots hide the boots). The four
readers of that list were found (0x80adbae0, 0x82d56de0, 0x82d577c0, 0x82d5a380: where the parameter's name is
used); the function that turns a group into setter calls was not traced. A mod reads the groups with
`await read.component(file, "EquipmentUserParam")`, `file` the file name of the actor whose pack holds them, and
hides their materials by name.

The per-bone bit hides nothing here: every shape of Link's model hangs on the bone `Root` (a shape is shown by the
bone it hangs on), so clearing `Head`'s bit changes nothing.

**Where it runs.** The main thread keeps each hidden material (the actor, and each unit of its model with a material
of that name, with the index) and publishes them as the table `actors.materials` when they change, once a frame after
the last of the mods' code and the journal's undos (a stop's releases). The site `actors.material` (`actor_materials`,
an inline table rule at the entry of GameActor's per-frame method, after `actors.bind`, x0 the actor) makes the
entries of its actor on the thread about to update it, through the setter: never from the main thread, as the game's
own gear writes the same words from the actor's update. With nothing hidden and nothing being given back no table is
published, and the site is one relaxed load.

**The game's own changes.** The site `actors.materialSet` (`material_set`, an inline table rule at the setter's entry,
x0 the unit, w1 the index, w2 shown; it answers w2) reads the same table: a call of the game's for a material in it,
on a unit still of the entry's actor's model and of the entry's model resource, has the game's value noted, and one
held hidden is made with `shown` 0, so the game's show is kept back while the mod holds it and its hide is remembered.
The core's own calls from `actors.material` pass as they are (a flag of the calling thread's, set around them). With
no table published it is one relaxed load.

**Held and given back.** Each entry carries the number of the main thread's intent (each hide and release a new one),
and the site acknowledges the number it made, the newest kept: a site still reading the table of a hide cannot make
its release look done. A held material found shown (first seen so, or shown by a way the setter's site did not see) is
hidden again and the game's state noted shown. Let go, it is set as the game last asked: shown when the game showed
it, left hidden when the game hid it, before or during the hide (a tunic put on while it was held). A release is kept
until the actor's update has made it, however long the actor waits; it ends unmade only when the actor is gone or made
again, or the unit is no longer that unit (below). An actor the list removes (no update for a while) has its hides
turned to releases, made should it update again.

**Units.** Each frame the main thread matches the model's units one by one, by the unit and its model resource: a unit
that stays keeps what was seen of it, and so does one away (not in the model now: the model being made again), its hide
or release made when it comes back; a new one with a material of that name takes the hide. One away is waited for
however long the model has no readable units (its count held), and for 60 frames of its own (`AWAY_FRAMES`) once it has
others: then the model was made again without it, and it is let go of, what was seen of it with it (a release so let go
of needs nothing: the new units carry the game's own values). So is one whose address is back in the model for another
resource, or that no longer reads as a unit of the setter's classes with that resource, except a unit still in the
model's list whose resource cannot be read as a model for now: that is a gap too, kept with its count held, until it
reads again (as its own resource: matched again; as another: let go of) or leaves the list (away: as above). Both sites
skip it meanwhile, so a change the game makes to it then is not noted. Each entry carries the unit's resource, and both
sites check it, and that the unit is in the actor's model now, before they use the index: a model made again between the
table's publication and the update, its unit at the same address, is left alone. `actors.materials` says a name is shown
when any unit with it shows it.

Why a unit that stays away is the model made again, in the lifted code (build e0f3ccfa): the actor's model part
(vtable 0x84c81020, made by f_808c77a0) makes its model in its set-up f_83b36330 (f_809dcd00, the model stored at its
+0x18), adds its units there (f_8051b820, a new unit and its entry pushed) and groups them once (f_835ae9b0, its only
caller); its tear-down f_83b391d0 destroys the model and clears +0x18. No other writer of the model's +0x20 and
+0x28 was found (a scan of the image for the model's writers), and none takes an entry out in one call and puts it
back in a later one. The grouping takes entries out for good in the set-up call itself (a group's first is put back
at the end in that call) (their units are reached through the group, never through +0x28, so they are not
listed and cannot be hidden by name). Units taken out and put back at the same address were found only in
models that managers own (f_83b0a9e0, f_831e1e80: emptied and filled again from a pool), none of which an actor's
part was found to hold (not every caller of the function that pushes an existing unit, f_80ddc350, was traced:
f_80ddc670 and f_80ddd700 not at all). So a unit away from an actor's model is in a model being made again, gone, or
one the grouping took out at set-up (alive, its setter still callable, seen only by a read during that call): the
setter's site skipping a unit away misses nothing the release would act on, apart from that last, which a hide never
reaches after the set-up. (A unit still listed whose resource cannot be read is not away: see above.)

**Every pass.** The bit is the model's, not a view's, so the part is very likely gone from the main view, the shadow
maps and any other view the model is drawn in alike (not yet seen in a scene with the sun's shadow). Keeping a part's
shadow while it is gone from the main view (what a first-person view wants for Link's head) needs a choice made per
view: the game's per-view culling of a shape, or the renderer leaving the shape's draws out of the main view only.
Neither is offered here.

In the game (a test mod, Kokiri Forest from the repository's `kokiri-start`): child and adult Link's hair, face and
eyes, and adult Link's tunic, hidden and given back; each held for 120 frames with none shown.

## Animations

`actors.animation`, `faceNames`, `play`, `expression`, `stopAnimation`, `setAnimRate`, `clearAnimRate`, `setAnimVar`,
`setAnimationRules` and the `animated` event work on an actor's **animation controller**. What was read (`layout/anim.rs`),
with the code index, a write-watch and a function-hit trace, then run:

- **The controller** is reached from the actor's components: the animation sequence component (+0x40), its info object
  (+0x18), and that one's current controller (+0x18). The info object is a registry of controllers (a count and an array);
  the game searches them last to first for a state's name and makes the one that has it current. A controller holds its
  slots (a count, and 72-byte records whose first word is the slot object). A slot object holds the playing state's name
  (a pointer to NUL-ended text), its speed (f32), its cross-fade in game frames (f32) and a flag whose bit 0 locks it (a
  play or a removal is refused). Link's controller has nine slots and Navi's two; the stable names (`body` 0, `face` 4,
  `voice` 6, `mask` 8) are Link's, seen by reading the names change in a run.
- **The names.** A controller names a state graph (+0x48): a resource whose states, sorted, are looked up by a binary
  search of `strcmp` over their names (real strings in the resource's pool, not hashes). A simple graph (one class) holds
  its states' records in a blob; a composite graph (another class) holds several simple ones. Any state of a slot's graph
  plays on that slot: no state says which layer it is for, so `faceNames` is the states whose names begin `Face`, the
  game's data's own convention, and `expression` plays one on the face slot. The registry's controllers' graphs together
  are the actor's set. A name the lookup does not find does nothing through the registry; on the direct path it empties the
  slot's state and name before the play fails, so the API checks a name against the list first. The list misses the
  states no record names (seen in the game: the `Wait` of a villager of Kakariko, `Npc_Hylia_012_Child`), so a state the
  game itself played on the actor passes the check too: one playing now, or one read by `animation` before (by any
  mod). The states read are kept for each actor while its set has the same graphs, and forgotten when it has others, when
  the actor goes and when no mod reads the actors any more. With no graph readable nothing is kept, and no name is
  refused either: the list is unknown then.
- **The play.** One function every animation node and the NPC face code reaches (37 callers) takes the controller, a
  pointer to a pointer to the name, the slot, an interpolation type, a start offset, a cross-fade and three flags, and
  answers whether it played. The site `actors.animPlay` is an engine site at its entry (`can_return`: a non-zero answer
  returns at once, with x0 0, the game's own refusal): the callback ([`game_core::anim::on_play`]) does nothing but one
  relaxed load while no mod listens (`animated`) or rules. With either, it reads the name, notes the play in a ring the main
  thread takes at the acquire phase (the damage notes' sequence lock), and applies the first rule that matches: a cancel,
  or another name, cross-fade or speed. The request function above it (a 48-byte record: the actor, the name's text, the
  slot, a speed, two floats, three bytes, the owning node, which may be null) is what `play` calls, from the actor's own
  update.
- **Where asks are made.** `play`, `setAnimVar` and `stopAnimation` are queued on the main thread and published as the
  table `actors.animOps`; the inline rule `actors.animate` (the `actor_animate` template, at the entry of the actor's update,
  with `actors.write` and `actors.bind`) takes each once by a compare-and-swap and makes the call on the thread about to
  update the actor, with the record on the stack below the caller's. An ask not taken in four frames is dropped.
- **The speed.** The player's step resets his slots 0 to 4 to a speed of 1 when it is 0.1 or more, at the start of his
  update; no other actor is reset, and slots 5 and up never are. The controller's advance, later in the same update, steps
  each slot's time by its speed. The inline rule `actors.animAdvance` (`anim_advance`, at the advance's entry) writes the
  held speeds there from the table `actors.animRates`. A hold keeps one state per controller it was published for (an actor
  may switch controllers, at most sixteen, the registry's; a controller without the slot, or one the actor left before
  anything was written there, takes none of that room). The state is behind a lock the rule and the main thread take; the
  rule reads and writes the slot inside it, so a row of an older table that a worker resumes late finds the hold as the
  clear left it. The first write keeps what the slot held (the speed from before); clearing a written hold makes it a
  put-back, written at that controller's next advance however late (the game paused, the actor frozen out of range) and
  once: the put-back is marked done by its own write, a failed write stays to be tried, and a speed the game sets after
  is its own. A hold never written is over at once, and a clear before any table had it drops it. A put-back is written
  only while the memory still holds the GameActor it was made for (a GameActor there, the same components and serial, no
  teardown state): a frozen actor removed from the list keeps it. Held again before the put-back, the speed from before
  the first hold is kept; held again after a hold that never wrote, the speed is read at the first write. The speed word is read
  and written whole (an atomic 32-bit access): the job threads write it while the main thread reads it.
- **Variables.** The controller's variables are an object (+0x40) with three setters by name (integer, float, boolean),
  each answering 1 when the variable exists; the name is the real string, not a hash. The game sets its own constantly,
  the face's emotion on events.
- **Stopping.** The removal function clears a slot's state and name with a cross-fade (a negative cross-fade is the
  frame's step) and refuses a locked slot.

Runs (2026-12-01, `dev.py game-tests` of a probe mod, headless from `kokiri-start`; the list is what the reader gave):

- **Reads.** `animation(link)` read nine slots (body 0 `Wait`, face 4 `Wait` before any face, voice 6 and mask 8 with
  their own); Navi two, a Deku Baba three, a rupee one. The names of Link's graph (119 first words of state records, sorted,
  then records of another size) include four `Face` states; a state record's word at +48 names the state it goes on to,
  which is how `Wait`, the default face and the lock-on face were found (not in the records' first words). Whether the list
  holds every state is not confirmed. The layer list behind the header's +0x6c is not the slots' (Navi's has twelve names
  for two slots): not used.
- **The hook.** `animated` told the plays the game asked (slot 4, the default face, cross-fade none, speed 1, no flags) and
  those a mod asked; Link idle makes none for ten seconds.
- **A play.** `expression` and `play` through the request made the slot hold the asked state at once (read on the same thread
  after the call), and the game's behaviour replaced it within the same update: Link's body went back to `Wait`, his face to
  its default. With a rule cancelling the face slot's plays, an asked face stayed 40 frames until the rule was cleared, then
  the default came back.
- **A rule.** A rule on the face slot's `FaceDefault` with `replace` turned the game's own play after a stop into another
  face (`changed`, held 10 frames); a cancel held the face; a mod's own play passed the rule.
- **A stop.** The removal cleared a face to the empty state at once; with the game's plays cancelled it stayed so.
- **A speed.** The held speed read back exactly (0.05, 0.5, 3, as the controller held them when read: the earlier note's 0.05 reading back 0 was not seen). Link's bones stood exactly still over 480 frames at speed 0, moved faster at 2
  and slower at 0.25 than at 1; the idle animation has variants of its own, so the sums of motion over windows are not a
  proportion: a controlled time-warp comparison was not made.
- **A variable.** `setAnimVar` of an integer the game's data does not have was refused by the game (the setter answered 0): the
  call and the answer are confirmed, an effect on a face or a body is not.

## Spawning

`actors.spawn`, `actors.remove` and `actors.despawn` use the spawner taken from
[#68](https://git.magicbean.dev/MagicBeanDev/Longshot/pulls/68) (co-op, whose two-game runs proved the calls): the same
routines in the same order with the same arguments.

- The create request: the game loads `Pack/Actor/<name>.pack` and makes the actor over the next frames. The request's
  state (the low 16 bits of its first word): 3 made, then taken; 4 given up; 5 and 6 failed.
- A request whose actor is not taken yet is cancelled: found in the queue of pending creates and freed, else its actor
  deleted. A request not made in 20 s is cancelled.
- A taken actor is placed once, with the engine's transform setter, and removed with the generic delete only while it
  is still the one made (its number and file name as at the take, its state 3 or 4).

Every call into the game is made from Link's own update, on the worker that updates him; the main thread only fills a
slot (64, every user's together) and flips its state, with release and acquire on each side. The gate, read there:

- **closed**: no save played, a save loading, a scene change, or the play clock not ticked since it was read or since it
  jumped: what was asked or made is removed at once, and nothing new is asked;
- **held**: the play clock stood 2.5 s (a menu, a pause), an event plays, or there is no event manager: nothing is
  asked, taken, placed or removed;
- **active**: everything else.

On another build, or with a routine missing, nothing is offered. The feature tests spawn a pot and an Octorok in the
game.

## The rules

Each kind of rule is a table published whole for an inline data rule of the lifted code: the site's C tests the table's
pointer and calls the host function for it (`hos_rules_life`, `hos_rules_spawn_max`, ...), which runs the rule in
`game_core::rules`. Never a script on a game thread.

### Who dealt a hit

The damage site `rules.lifeHit` is just before the damage's compare-and-swap of an actor's life (the new life in w12).
A write that lowers a life reaches the rules with the life component, the life loaded, the life the game is about to
write and the hit. The same function's other compare-and-swap (`player.lifeWrite`: `add w12, w11, w10`, the life plus
a change of the game's own reckoning) is not the damage's write: the mods' rules never ran there, and only Link's last
rules (`last`, Damage taken's) do, in the core's engine callback (`game_core::rules::life_last`, over the published table
read with its reader count). Which of the two a hit goes through is said in the log, the first 32 at each
(`damage: Link's life <old> -> <new> at <site>`); not yet seen in a run. Who hit is read there, only when a rule names it or the hits are watched:

- the parts of the hit: the game sums the internal damage calculator's damage (+0x1350: its own hits, a burn, and a
  mod's scripted hit) and the external one's (+0x228: a blow or a shot) into the hit just before the write;
- the source, only with an external part: the external damage calculator's last attacker, an actor link at +0x238
  (filled before the write and kept after it, so it is left out of a write with no external part): a projectile, or
  the attacker for a blow;
- its owner: the source's Shootable component's creator link (+0x70), else its own creator link (+0x438, what
  QueryActorGetCreatorLink reads), else the source itself, but only when neither link names a creator (its id all
  ones, or no handle: never filled in): a creator
  link that is set but stale, being deleted or unreadable leaves the owner unknown (`rules::link_source`), never the
  source itself;
- the source kind: `player` when the internal part is marked Link's (bit 0 of +0x1370, written with the internal part
  and copied to +0x18b8 after the write, which QueryGetLastInternalDamageIsDamagedFromPlayer reads) or the external
  part's owner is Link (`Player`); unknown when the external part's attacker link is set but stale, being deleted or
  unreadable, or its owner cannot be read; `other` otherwise, an empty attacker link included (its id all ones: the
  game names no attacker, as for a Deku stick breaking). The game
  marks only its internal hits: a run read the old source kind (the mark alone) `other` for Link's sword, charged
  sword and slingshot;
- what it was dealt with, only with an external part: the external damage's kinds (+0x2c0, its ExternalDamageTypes,
  a bit a kind; what QueryDamageCalculatorIsOnDamageType tests), named as the game's own list of them names them
  (`game_core::rules::DAMAGE_TYPES`: bit 7 is `Bomb`, which QueryIsDamageTypeBomb tests). Which of Link's items deals
  which kind is from the game's attack data (each attack's `DamageType`): his sword `SmallWeapon`, a Deku stick and
  the Biggoron's Sword `LargeWeapon`, the slingshot's seed `SlingshotBullet`, an arrow `Arrow`, a bomb or a bombchu
  `Bomb`, the boomerang `Boomerang`, the hookshot `Hookshot`, the hammer `Hammer`, Din's Fire `Fire`. A fire or light
  arrow carries `Arrow` alone: its element is not among the kinds. The
  game names Link's attacks themselves (its attack identifiers) only for the jump attack and the full spin, so the kind,
  not the identifier, is what tells his items apart.

Addresses go with their serials, so a source names the actor only while it is the same one.

Seen in a run (Windows 10, Radeon RDNA3, 2026-12-04, `actors.damaged` logged): Link's slingshot (a seed: the source is
Link, no seed actor), sword, charged sword and Deku stick, and his bomb on an enemy (the source `Item_Bomb`, its owner
Link), each `player`, as `slingshotBullet`, `smallWeapon`, `smallWeapon`, `largeWeapon` and `bomb`; his own bomb's
blast on him `player` and `bomb`; an Octorok's rock on him, a Peahat's blows, and the Octorok's rock sent back at it by
his shield each `other` with the enemy as the source, `body`; a Deku stick breaking `other`, no source, `durability`.
None read unknown.

A second run (the same PC, 2026-12-04; a mod tripled hits with `fire` and multiplied those with `beam` by 5): the
Master Sword `smallWeapon`, the Biggoron's Sword `largeWeapon` (4 a blow, 8 a jump attack), the Megaton Hammer
`hammer`, an arrow, a fire arrow and a light arrow (2, 2 and 14) `arrow` with neither rule applied, a bombchu (the
source `Item_Bombchu`, its owner Link) `bomb`, Din's Fire `fire` (6, tripled to 18), each `player`. A fall on Link,
fire on the ground under him, and a ReDead's bite while it holds him (1 a bite, again for as long as it holds) each
`other`, no source, no kind: they are internal hits, which carry neither. The boomerang and the hookshot only stunned
the enemies they hit: no damage, so no `actors.damaged`.

A third and a fourth run (the same PC, 2026-12-05): the boomerang and the hookshot each killed an Octorok, `player`
with Link as the source and owner, `boomerang` and `hookshot`; a Deku stick on a pot `player`, `largeWeapon`. On a build
that tells an empty attacker link from one that cannot be read, a Deku stick breaking read `other`, no source,
`durability` (the game leaves its attacker link empty), and a mod's scripted hit (`actors.damage(1, link.actor)` on an
Octorok) read `player`, no source, no kind: an internal hit, marked Link's. Not run: Linux.

The damage watch (`actors.damaged`) publishes the table even with no rule,
and notes each hit after the rules in a ring the main thread takes at the acquire phase.

How the rules combine for one hit: the rules of the hit's side whose `where` all hold; the hit multiplied by every
`scale` in order and rounded to the nearest quarter heart; every `add` added; clamped to the largest `min` and the
smallest `max` and never below 0; the life written is the life loaded less that hit, within 0 and the maximum. A write
that does not lower the life, and a hit of 0, are never changed.

### A blocked hit

`actors.guarded` is told from the core's site `actors.guard` (`game_core::guard`: its callback only reads, and is set
only while a mod listens, so with none the site is dormant and a hit costs its flag's load), at the function the game hands a blocked hit to the actor that blocked with (`f_80addb90(record, hit)` in build e0f3ccfa), the
same for Link's shield, his Nayru's Love and an enemy's guard. Found from the game's own queries and runs (Windows 10,
Radeon RX 7800 XT, 2026-12-05):

- The life component answers three guard queries (the defender's guard type, the attacker's, and where the defender
  that guarded is); the code index (`scripts/re.py`: a query's work is slot `0x138` of its class's vtable) gives the
  fields they read: the defender's guard type at life `+0xf4`, the attacker's at `+0xf0`, two flags at
  `+0xde` and `+0xdf`, and a link to the defender that guarded at `+0xc0`.
- The write-watch on Link's life component while he blocked an Octorok's rock named one writer, the guard function: x0
  is a guard record inside the life component (`+0x88`), x1 the hit. It keeps the hit's guard type (hit `+0x58`) as the
  defender's (after changing one value: the site reads it before), copies hit `+0x8a` to `+0xdf`, and a sequence that
  rises by one at each block. A per-frame clear zeroes the record's attacker side; the defender's guard type is cleared
  later by something the watch does not see, so it is read at the site, never from the field later.
- The guard type is the reaction the block gives the actor that blocked. The API names only the values runs saw in a
  block, by what the block did (`game_core::layout::guard::REACTIONS`, the enum `GuardReaction`): 3 `held` for a rock on
  Link's Deku or Hylian Shield, a hit his Nayru's Love took, and a Wolfos blocking his sword; 4 `staggered` for a
  Skulltula turning his sword away; 5 `knockedBack` for a block that knocked him back. Any other value is told as null
  until a run shows what it does.
- The function also takes a hit that landed, with guard type 0: a run of the event told each of a Wolfos's
  landed hits as a block. What tells them apart is hit `+0x64` (kept at life `+0xd8`): non-zero for every block (2; 0xc
  once, a block that knocked Link back), 0 for every one of 13 hits that landed (a dump of hit `+0x50..+0xa0` at the
  site). Only a hit with it set is told. A run of this branch's own build (Windows 10, RX 7800 XT, 2026-12-05, a mod
  logging `damaged` and `guarded`): no landed hit was told as a block (9 of Link's on Wolfos, a cut of grass, 3 scripted
  hits, 2 on Link); each block was told once: 16 of a Wolfos blocking his sword (3), 2 of his shield (3), 3 that
  knocked him back (5), 7 his Nayru's Love took (3, or 5 for a heavy blow, with `nayrusLove`). Bit 5 of hit `+0x8a` was
  set for each Nayru's Love block and clear for a shield's (`nayrusLove`). The record does not say which shield.
- The site runs on the game's worker threads; its notes go through a bounded queue (a sequence a slot: a slot is
  written again only after the main thread has taken it, so a writer held up across a wrap cannot overwrite a newer
  note; past 256 notes between two frames the newest are dropped and counted). The main thread takes them after the
  frame's other events (`guarded` is order 32, the last).
- Who dealt it: the hit's first field (`+0x00`, `game_core::layout::guard::HIT_SOURCE_AT`) is an actor link to what
  hit. A run that logged every live actor link in the hit's first `0xa0` bytes and the record's first `0x100` at each
  block (Windows 10, Radeon RX 7800 XT, 2026-12-06, two runs, 43 blocks) found it alone in the hit, and the same link
  kept in the record at `+0x80` (life `+0x108`): Link's sword when a Wolfos blocked it (the Master Sword 18, Biggoron's
  Sword 5), a Wolfos on his shield (8), a rock on his shield (2), a Tektite his Nayru's Love took (6) or his shield
  took (4). It is read at the site as the damage's write reads its attacker (`rules::link_source`: the actor, then its
  owner from the Shootable component's creator, else its creator link, else itself when neither names a creator, as
  above) and told as `sourceKind`,
  `sourceKey`, `sourceType`, `ownerKey` and `ownerType`, as `actors.damaged` has them. At a block they are read on the
  game's worker with copies that never fault (`rules::Reads::Copied`, `host_sys::mem::copy_out`): the attacker or its
  creator may have been released since, and on Windows a plain read of a page the game gave back would fault and commit
  it. The actor's serial is read while its handle still names it (the handle is read again after), so a handle given to
  another actor between the reads is unknown rather than the new actor. Link's blow is told by his
  sword's actor (a blocked hit's link names the weapon), where `damaged` names him; its owner is Link.
- A run of this reading (same PC, 2026-12-06, 31 blocks, a mod logging each `guarded`): a Wolfos blocking Link's
  Master Sword (19) read `player`, source `Weapon_Sword_Master`, owner `Player`; his shield on a Wolfos's blow (5)
  `other`, source and owner `Enemy_Wolfos`; his shield or Nayru's Love on an Octorok's rock (3) `other`, source
  `ScrubDeku_DekuNut`, owner `Enemy_Octorok`; Nayru's Love on a Tektite (4) `other`, source and owner
  `Enemy_Tektite_Blue`. Not run: a hit with no attacker at a block (an empty link: its id all ones, or no handle; read as `other` with no source), a
  stale link (unknown), Linux.
- Not told: what it was dealt with. At every block of the logging runs the defender's external damage (its attacker
  link, its hit and its kinds of damage) was empty, so `damageType` has nothing fresh to read there.
- In the Hall of Fallen Foes (a dream stage) a run saw neither Link nor any hit, so neither event may be told there.

### An actor's life at spawn

The sites `rules.lifeInitMax` and `rules.lifeInit` are in the function that sets a life component's maximum and life
from the actor's data, at its creation and its reset: the first, as it stores the maximum (w8), rules it; the second
holds the life that follows to it. Link's component is synced with his save and never reaches either store; he is left
out besides. Read from the code; the feature tests are its only runs.

### Heals and falls

The scale rules (an amount multiplied by every matching rule's scale, rounded to the nearest whole one, halves up, at
least 0; 0 and a negative amount are the game's):

| Rule | Site | Where |
|---|---|---|
| heals | `rules.heal` | a pickup's heal just worked out (its unit amount times the count, w8), before it is stored |
| falls | `rules.fall` | a fall's damage just loaded (w8), before it is stored in the damage dealt |
| rupees | `rules.rupees` | the pouch's add about to add rupees to the wallet (w28 the amount, w24 the reason's number) |

## Invincibility

A life component holds two lists of names (u32 hashes of the names the game's behaviours give): those that hold its
actor invincible, and those that hold it invincible with no reaction to a hit. Each is a ring: its storage, its size,
where it starts and how many it holds, at +0x1c28 to +0x1c38 and +0x1c60 to +0x1c70 of the component. The behaviour node
OneShotLifeSetInvincible (its parameters InvincibleFlagName, IsNoReaction and on or off) adds or takes off a name
through one function for each list; the no-reaction one, asked to take a name off, empties its list, and it tells the
actor's other components when its list fills or empties. QueryLifeIsInvincibleNoDamageReaction asks whether the
no-reaction list holds a name (any, with none given).

The game takes "invincible" as either list holding a name, unless the component's +0x1d18 has bit 6 set (read as a hit
that lands anyway), in Link's hit checks and in other actors' code. The player's parameters give him a moment of it
after a load (the sequence AfterLoadSaveData sets it), a revival fairy, Farore's Wind and a knockback
(AfterLoadInvincibleTime, AfterRevivalFairyInvincibleTime, AfterFaroreWindInvincibleTime, KnockbackInvincibleFrame).
Read from the code, except where Invincible's runs below saw it.

The Debug tab's **Invincible** (`game_core::invincible`) keeps Longshot's own name in Link's no-reaction list, through
the game's own function (the location `player.lifeInvincible`) at his update (`player.update`), and takes it out when
the row goes off: through that function when it is the last name, else by hand, the game's own names kept in their
order (the function, asked to take one name out, empties the list). Seen in the game (child Link standing in Kokiri Forest, three Keese and an Octorok spawned around him):
with it off, Keese hits took his hearts and moved him up to a metre; with it on, no hit reached him and he did not move,
also after a map change; turned off in play, the next hit landed.

## What a game run has to confirm

- Whether the game freezes far actors, and how far: such an actor is removed and spawned again with a new key.
- The fields marked read from the code (`lifter`, `target`, `action`, velocity, ground) on a few actors.
- `player.target()` and `player.attention()` on an enemy removed (not killed) while locked on.
- `player.attention()` with Navi in a mode other than 4 and 0 (0 seen in a cutscene).
- `sourceKind` and `damageType` on Linux.
- `actors.guarded` on Linux.
- Writes: a life, a position and `shown` set on an Octorok hold, and a scripted hit kills it the game's way.
- Sounds: an event that loops (whether the play's handle ever stops it), and an actor whose table changes with its
  state.
- A lit bomb lights, counts down and blows up; an answered `isDead` changes what its tree does, and nothing else.
- Attaching: which bones follow as expected, each mode, and a child that lasts (an unbreakable one, such as
  `Weapon_DekuStick`).
- The [octorok-ambush](../../modding/examples/octorok-ambush) example: an Octorok appears a few seconds after a
  map change and is removed a minute later, and nothing is left at a load or a map change.
- Life at spawn: a ruled maximum on a new enemy, and Link left as he is.
- Posing: `set` on several models; which of the game's passes turn a bone after the pose; the two callback methods (not seen run); an actor posed and then held drawn in its pose.
- Holding still: an enemy held mid-attack, and its hit boxes and sound while held.
- Invincibility: a void, drowning, lava and a grab (Like Like, Wallmaster) with Invincible on; the game's own moments of
  it (a revival fairy) cut short when the row goes off; enemies that ask whether Link is invincible.
- Animations: the full name list (whether a state is left out of the records read), a speed against a fixed animation
  (the time-warp comparison), a variable the game's data has, Navi's and an enemy's `play` and `expression`, the rules over an
  enemy's own plays, a stop of a body slot.
