# Improve the 3D Building and office view

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**Review, 26 December 2026** · Baseline `e1c8c8e8` · Fixes pending

**Fix the overlapping floor surfaces first.** In Chrome, a fixed point on the exposed floor
alternated between gray and brass as the camera moved. Separating the surfaces in memory stopped
the changes at all 200 sampled points. This explains a reproducible form of the reported flicker.
It leaves open whether the user also sees flashes on models, at the Tower transition or during loading.

| Order | Priority | Finding | Evidence |
| --- | --- | --- | --- |
| 1 | High | Multiple faces compete for the same depth on exposed floors | Controlled pan and zoom replay |
| 2 | High | A discarded refresh can leave the list and inspector behind the scene | Controller replay and workspace request flow |
| 3 | High | A recovered WebGL view can hide both canvas and notice | Same-host remount in Chrome |
| 4 | Medium | Fit clips content and zoom can repeatedly switch modes | Narrow viewport replay and threshold logic |
| 5 | Medium | Tower draws the interior and camera input serializes the whole floor | Renderer counters and state size |
| 6 | Medium | Walking paths cross furniture and errands can imply the wrong origin | Grid replay and producer-to-consumer trace |
| 7 | Medium | A live update can combine work from different database snapshots | Query and stream review, race test pending |

## What should stay

The Departments workspace dynamically imports Building only when needed. The Rust application
owns visible departments, desk access, layout and work. The server renders a usable list and
embeds the same projection as JSON. The stream subscribes before reading, rechecks scope,
sends an initial floor and compares later reads with a mirror. A live stream owns same-floor
work. The workspace owns navigation, selection URLs, list structure and inspector HTML.
Keep the server's 30-second recheck, including undrawn desks and other floors, and keep Building
free of a second browser poll. Preserve Map and Directory behavior, the existing content policy,
reduced motion, the 40 moving-figure limit and the model inventory limits.

The main maintenance problem is shared ownership of state. `mountBuilding` spans
`assets/building/building-view.js:307–1431` and coordinates DOM, transport, camera, rendering and
actors. `createSceneKit` spans `assets/building/scene-kit.js:185–935` and creates both geometry
and mutable scene state. Extract the relevant decisions with each fix. Keep the public
`mountBuilding(host)` lifecycle small. When adding a browser module, register its route and bytes
in `src/adapters/http/routes/building_assets.rs:170–207` and propagate the content fingerprint
through imports. Both current first-party modules share one version under immutable caching.

## 1. Remove flicker during movement

**Cause.** In `scene-kit.js:477–480,508–526`, the slab spans y = −0.45 to 0 and the brass
“perimeter” is a solid box spanning −0.08 to 0 across the entire slab. Their top faces overlap.
The lower storey's cap also ends at 0 relative to the open floor. In the lobby the island grass
ends at 0 (`466–467`). Office tiles hide parts of the overlap, leaving it especially visible on
a sparse floor. Equal depths allow different surfaces to win as the view changes (z-fighting).

**Replay.** Run `node plan/improve-3d/probe-flicker.mjs` with the repository Playwright install,
or `BROWSER_CHANNEL=chrome node plan/improve-3d/probe-flicker.mjs` with installed Chrome.
The probe routes requests to local assets and mounts the shipping controller on synthetic markup.
It waits for all 32 models, uses light mode and reduced motion, then drives pointer and wheel events.
It samples a 20 × 10 grid of fixed world points on an exposed part of floor 1, reprojecting them
after every render. A switch requires red minus blue to cross both −10 and +20. This distinguishes
the two materials even when specular brightness changes. No app files or stored data are modified.

| Chrome 159, 900 × 480 stage, one north office | Pan switches | Zoom switches | Scene builds |
| --- | ---: | ---: | ---: |
| Shipping scene | 200/200 | 200/200 | 2 |
| Same scene with only the slab raised 0.005 units | 0/200 | 0/200 | 2 |

One point changed from RGB (77, 85, 101) to (177, 157, 98) and back. Zoom stayed between
22 and 42, below the Tower threshold of 46. The experiment isolates depth overlap without
a mode change, SSE traffic, a scene rebuild or animation. The probe reports measurements.
Its color thresholds and mesh selector are specific to this baseline.

**Change.** Give the exposed floor one top face. Build the brass border from non-overlapping
edge strips or a ring. End the storey beneath the slab at its underside and keep the island
surface outside or below the lobby footprint. Define the elevations together. Check the
hallway, door sill, wall corners, selected desk rings and other thin markings for overlaps.
Keep hit targets aligned. Raising the slab in the probe is a diagnostic control. Avoid a
global depth override, arbitrary render order or a camera debounce that leaves duplicate faces.

**Focused proof.** Add a Node scene geometry test that fails on overlapping visible, coplanar
faces of different materials in the lobby and on an upper cutaway. Account for hidden groups,
shared edges and intentional overlays. Run it in the frontend gate in `scripts/check.sh` and CI.
Repeat the sweep on the real Departments page after the fix, inspecting the exposed surface
in both themes at device pixel ratios 1 and 2. Require no alternating materials and no rebuild
while dragging or scrolling. Check normal motion, pinch, a dense floor and Tower transitions
separately. Adapt the diagnostic selector if the mesh changes. Use geometric assertions for CI
so GPU-specific colors do not become a brittle pass condition.

## 2. Confirm that structural changes reached the HTML

In `building-view.js:857–870,984–1016`, a new stream structure records `refreshedFor` **before**
dispatching a request. Updating badges cannot add a missing desk, remove an obsolete link or
rename an office. `src/adapters/http/pages/department_workspace/workspace.js:242–271,273–292`
can discard a successful background read when a section request overlaps it. That path does
not queue another read. A failed request also leaves the key consumed. The stream mirror may
then be unchanged, so there may be no further frame to prompt repair. In a controller replay,
page A followed by stream A, B, B issued just one refresh even when no HTML was applied.
The silent section-overlap case still needs an end-to-end replay.

**Change.** Track the requested structure separately from the last applied page structure.
Have the workspace acknowledge application, deferral, supersession or failure. Coalesce to the
latest pending change for the same host and floor. Drain deferred work when the last section
finishes, even if no more SSE events arrive. Discard old generations on navigation. For failed
reads preserve visible retry feedback and use bounded recovery. Retain the loop guard for a
successfully applied page that consistently disagrees with the stream. Preserve newer live
work and clear obsolete work indicators and actions as soon as the projection loses them.

**Focused proof.** In `scripts/tests/departments-browser.mjs:1260–1312,1402–1455`, extend the
existing request-count checks to assert actual desk addition and removal, names, selection and
inspector contents. Hold a section response over a structural read, release it and send no new
frame. Also test a 503 followed by recovery, repeated A → B → A → B changes and navigation
during the retry. Exercise both canvas and list-only modes. A stable mismatch must settle without
a loop. Use `page.clock.fastForward(35000)` for the quiet interval and individual clock advances
for retries. Preserve the same-URL paused notice until the replacement stream opens.

## 3. Make WebGL recovery and model loading one lifecycle

In `building-view.js:1153–1183,1265–1289,1361–1384,1409–1429`, failure hides the stage.
Successful initialization hides the notice but never unhides the stage. Workspace morphing
preserves both hidden flags and tab visibility can remount the same host
(`workspace.js:88–101,149–174,341–349`). With context creation disabled on the first mount and
restored on the second, Chrome reported WebGL active, both elements hidden and zero stage
rectangles. After a simulated context loss, a theme change still produced another scene build.

The first cold build finds an empty model cache. `scene-kit.js:144–170,292–349` returns no
holder for an unrequested model. A second build after all model promises settle resets actors.
One slow model delays unrelated furniture. A warm remount can build all the clones twice.

**Change.** Give the renderer a disposable lifetime separate from the stream and list.
Explicitly set stage, controls and notice visibility on each transition. On loss or partial
initialization failure, cancel frames and detach graphics listeners, observers and stale model
callbacks. Restore once or remount cleanly, keeping the latest document and selection. Start
model requests before placement, attach to current holders as each resolves, and invalidate
one frame. Reuse the generation guard and shared model cache. Keep a visible substitute for a
missing essential model. Remove the unconditional second build.

**Focused proof.** Extend the existing WebGL fallback tests with loss during loading, theme
change after loss, same-host hide/show, a delayed model and a failed robot request. Assert
one visible canvas after recovery, usable live list throughout, no detached renders or duplicate
streams and one build for unchanged structure. Check the model inventory and asset fingerprint
tests with `cargo test --locked --offline --lib building_assets`.

## 4. Fit the actual viewport and stabilize the Tower transition

`building-view.js:39–49,230–234,624–644,1106–1124,1265–1274` resets Fit to distance 30
regardless of aspect ratio or floor count. The stage also uses a minimum virtual width of 320.
At 360 × 352, Fit left 5 of 48 desk centers and 14 of 144 seat centers outside the viewport.
Tower uses the same fixed look-at height for every tower. Wheel input advances four units
for any delta, even zero, and crossing distance 46 immediately toggles the facade. Repeated
crossings can look like flashing. That is a separate risk from the reproduced depth conflict.

**Change.** Fit projected floor bounds with padding using the actual stage aspect. For Tower,
use the whole building's height and center. Separate framing from mode so fitting a narrow
floor cannot accidentally enter Tower. Preserve user pan across resize within visible bounds.
Normalize wheel units, ignore zero input and use distinct enter and exit thresholds for Tower.
Use the same mode for the label, picking and group visibility.

**Focused proof.** Test projected corners, desk and seat centers after Fit at narrow and wide
sizes, on a tall tower and after rotation. Exercise wheel, pinch and buttons on both sides of
the threshold. A small oscillation must not alternate modes. Validate real picking after resize
and Fit on the rendered page, including unreadable desks.

## 5. Bound the work per frame and per update

**Measured cost.** With eight offices, six desks each, three seats per desk and no people or
leads, the scene created 144 mixers. After loading, Chrome at 360 × 352 reported 1,458 calls
and 517,828 triangles in Floor and 1,483 calls and 518,128 triangles in Tower. These are
single-frame submission counts under reduced motion, not frame-rate measurements.
`scene-kit.js:303–331,501–526,823–829` disables frustum culling on every cloned mesh and
toggles only the upper shell. At normal motion `building-view.js:1292–1313` ticks all mixers
even when the shell obscures them. The 40 moving-figure limit counts travelers separately.

**Input cost.** `writeStateAttribute` at `building-view.js:671–742` projects every desk and seat
and serializes positions, counts and camera state on each pan or zoom. Even short synthetic
IDs yielded a 16,852-byte attribute. A single work-only floor update can repeat this for each
changed desk and then scan the list again (`785–870,915–922,949–982`). Normal animation
does not publish every frame, so the attribute is also a poor source of current frame metrics.

**Change.** Hide the detailed floor in Tower and suspend its visual updates. Keep processing
live data, expire transient activity and reconcile on return. Restore culling for static clones
and validate skinned bounds separately. Coalesce input, dirty desk IDs, DOM updates and state
publication per frame. Cache DOM indexes only until the next morph. Keep the range and accessible
state current. Expose expensive diagnostic snapshots on demand and migrate browser assertions
in the same change. Profile remaining calls before instancing repeated static meshes.

**Focused proof.** Compare the same synthetic dense floor and a sparse lobby before and after.
For a fixed exterior, Tower draw calls must be independent of seat count and interior mixers
must receive no ticks. Check live work on return, quiet reduced-motion frames, a 20-desk burst,
a full resync and continuous dragging. Assert at most one diagnostic publication per frame.
Record draw calls, mixer updates, main-thread time and frame times on a named browser and GPU.

## 6. Align movement with office geometry and known work

**Paths.** `building-view.js:24–36,73–144,477–510` duplicates the room layout and treats desk
footprints as walkable. `scene-kit.js:352–376,653–673,699–719` places the furniture separately.
On the eight-office fixture, all 144 seat homes reached the tea point (24.25, 12.75). Of those
paths, 120 contained a cell center strictly inside a 1.7 × 1.0 desk hit box. This measures
intersections with the picking proxy. Exact mesh collisions remain to be checked.

Compute room, doorway, desk, seat and amenity positions once in a pure layout helper. Give the
grid real obstacle footprints and actor clearance. Route to approach points, reserve traversable
aisles and skip a decorative walk if there is no safe path. Keep doors and lift routes usable.
Tie the moving robot's pick and highlight to its visible position or leave the selectable agent
at its seat and use a separate decorative actor. Today only the robot holder moves.

**Errands.** `src/adapters/persistence/building.rs:61–71` collects parents of all open runs.
`src/application/department_workspace/building.rs:741–771` sorts the distinct desk IDs.
`building-view.js:405–423,908–912` uses the first drawn origin in another office whenever
the total rises. If a parented run stays open and an unrelated run starts, the new trip can
wrongly start at the old parent. A run replaced at equal total produces no trip.

Treat the animation as a hint of increased work. Use the lift for ambiguous increases.
If exact origin is required, derive an authorized per-increase signal server-side with explicit
coalescing and reconnect semantics. Never infer run identity from aggregate counts. Remove the
duplicate origin list from the desk envelope and its JS fallback together if changing the wire
format (`src/adapters/http/routes/building_events.rs:90–98,203–217`).

**Focused proof.** Extend `scripts/tests/building-pathfinding.test.mjs` to cover all homes and
targets, including the lobby and both sides using server slots 0–3. Assert clearance along
segments, or an explicit safe skip. Exercise picking a wanderer, recall on work, an existing
parent plus an unrelated increase, multiple parents, same-count replacement and reduced motion.
Keep retries and full resyncs from replaying old errands. Run the stream tests if changing payloads.

## 7. Make one work reading internally consistent

**Risk from source inspection.** `src/application/department_workspace/building.rs:615–628`
loads totals before desk work. The wake path at `647–680` reverses that order.
`src/adapters/persistence/building.rs:345–434` reads counts, active seats, origins and totals
through separate pool queries. A run completing between the count and seat reads can yield a
working desk with its formerly active seat dark. A subsequent recheck can repair this, but
`building_events.rs:338–364` can publish the mixed result first. This race was not induced
against PostgreSQL during review. It is separate from movement flicker.

**Change.** Build a deterministic failing replay first. Use a single application port operation
for one work snapshot, with explicit open-floor and summary scopes. In the adapter use a single
statement or short read-only repeatable-read transaction for related work queries. Keep ordinary
wakes limited to the floor and aggregate counts over all authorized desks, including undrawn
ones. Preserve current scope checks and the stream's full-read fallback. Avoid holding a
transaction while waiting for events or sending frames. Regenerate SQLx metadata if SQL changes.

**Focused proof.** Run competing writers starting and finishing runs while reading the real
page and consuming the stream. Arrange a controlled transition between reads. For a single
known run and agent, each frame must describe one possible committed state. Verify convergence
against a fresh read, revocation, the 20-desk cutoff and no building-wide query on ordinary wakes.
Run the database-backed `building_events` and `department_workspace_building` filters.

## Verification and release

For each batch run its focused checks above. Use an isolated migrated test database for Rust
and fixture exports. From the repository root, select the relevant commands below. The browser
export filter covers both the base and live producers.

```sh
node --test scripts/tests/building-pathfinding.test.mjs
cargo test --locked --offline --lib building_events
cargo test --locked --offline --lib department_workspace_building
export DEPARTMENT_BROWSER_FIXTURES="$(mktemp -d)"
cargo test --locked --offline --lib department_workspace_export_browser_fixtures -- --ignored
node --test --test-name-pattern=building scripts/tests/departments-browser.mjs
```

Run the Departments browser checks for batches 1–6. Include Map, Directory and section navigation
tests when changing the shared workspace. Run `npm run check:css` for style changes and
`cargo test --locked --offline --test source_modules` for added or moved Rust files.

After all fixes, run `./scripts/check.sh` once for formatting, offline compilation, fresh
migrations, SQLx metadata, database-backed tests, browser protocols and repository gates.
Record commands, results and unavailable checks. Repeat affected checks after corrections.
Keep the movement replay alongside the structural tests and record any residual flicker by
surface, device, theme and camera range.

### Review evidence

- `node --test scripts/tests/building-pathfinding.test.mjs` passed all five existing tests.
- `node --check plan/improve-3d/probe-flicker.mjs` passed. The Chrome command in batch 1
  reproduced the result above. The probe is diagnostic and exits successfully on a measured
  defect. It does not assert an implementation fix.
- Additional one-off Node and Playwright probes used the repository modules and synthetic
  projections for loading, visibility, refresh requests, Fit, render cost and path intersections.
  They did not exercise the database-backed Departments page. The full implementation suite
  remains a release gate for the fixes.
