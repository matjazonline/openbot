# 02 Scene and navigation

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome

The Building view draws the data of [batch 1](01-building-model-and-reads.md) in 3D. A person can
drag it, zoom it, change floor and select an office, desk or seat. The look lives in one place, so
the design can change later without touching data or behaviour. Second of four batches.

## Where it stands

- The workspace region is server-rendered and swapped by htmx. Its script,
  `src/adapters/http/pages/department_workspace/workspace.js`, keeps zoom, refresh and focus across
  swaps, and stops on navigation.
- Selecting a department fills the shared inspector (`inspector.rs`). The detail page and settings
  links follow the Administration table of `docs/departments.md`.
- Scripts are served from `/assets` and the content policy is `script-src 'self'`
  (`src/adapters/http/security.rs`). htmx is vendored as a pinned, versioned file.

## Batch 02A The library and the look

1. Vendor three.js as pinned, versioned module files under `assets/`, the way htmx is vendored:
   the core, the glTF loader, and the two helper modules the loader and rigged figures need, all
   from the same release. Pin the current release at implementation time; the concept renders
   used three.js 0.170.0. Load them only on the Building view, as module scripts. No CDN, no bundler, no second
   library.
2. Split the browser code in two modules:
   - **Scene kit**: every model, shape, colour, light and size. Offices, desks, agents, people,
     outside workers, plants, artwork, lifts, storeys, the island and the sky.
   - **Building view**: reads the JSON, asks the kit for objects, places them, and owns the camera,
     picking, selection and updates.
   The user will revise the design (README decision 5). That revision must be a change to the scene
   kit alone. `plan/building-3d/renders/world.js` is the starting point for the kit: it names each
   model and shows how it is placed, tinted and posed.
3. **Models.** Copy the glTF files the kit names into `assets/` under versioned names and serve
   them from there. Fetch nothing from polyfork.dev at run time. The kit lists every model it may
   load; a test fails when a listed file is missing or an unlisted model file is present. Load
   them once, on the Building view only, and reuse one copy of each across the floor.
4. **Content policy.** The models have no textures. Prove with a browser test that one static model
   and one rigged figure load and draw under the unchanged policy before building on them. A later
   design that needs textures, workers or WebAssembly is a deliberate policy change, decided then,
   with its own test.
5. **Built in code**, with flat colours: storeys, walls, floors, windows, islands and sky.
6. **Figures.** Every agent is the one robot model, tinted with its department's colour. Company
   people and outside workers use the people models. A standing figure plays its idle clip and a
   moving one its walk clip. None sit.
7. Follow the application's light and dark theme through two palettes in the kit. The renders show
   the dark one.

## Batch 02B Navigation

1. **Drag pans, wheel and pinch zoom.** Buttons for zoom in, zoom out and fit sit on the view, as
   on the map. Pan and zoom are clamped so the building cannot be lost off screen.
2. **Zoom has three ranges.** Far: the whole tower, each storey lit by its open work. Middle: the
   open floor from above. Near: one office.
3. **The lift** lists every floor with its name and a count of agents working now. Choosing a floor
   changes the URL, opens that floor and hides the floors above it. Floors below stay as storeys.
4. **Selection.** Clicking an office, desk or seat selects it, marks it in the scene, and loads the
   existing inspector for its department. A desk the viewer cannot read is drawn and cannot be
   opened. Selecting an agent highlights all of its seats on the floor.
5. **State survives a refresh of the data.** Camera, open floor and selection are kept when the
   region is refreshed or a live update arrives, as the map keeps its zoom today.
6. **Stop cleanly.** Leaving the view, swapping the region or hiding the tab stops the render loop
   and releases the graphics context, following the existing `stop` path in `workspace.js`.

## Batch 02C Without the canvas

1. Under the canvas, render the floor as a real list: each office, its desks and its seats, as the
   same links the map uses. This is the keyboard and screen-reader route, the fallback, and what
   browser tests click.
2. If the browser cannot create a 3D context, show the list and one line saying the 3D view is
   unavailable. Map and Directory are unaffected.
3. With reduced motion requested, nothing moves on its own; lights and counts still update.

## Bounds

- Only the open floor is built in detail: at most 8 offices, 6 desks an office and 3 seats a desk.
- Other floors are one box each with a lit-window pattern, whatever the height of the tower.
- At most `MOVING_FIGURE_LIMIT` (40) figures move at once; batch 3 chooses which.
- The model set is at most `MODEL_FILE_LIMIT` (64) files and `MODEL_BYTES_LIMIT` (16 MiB) in
  total. The concept renders use 48 files, under 10 MiB.

## Focused checks

Assert state, never pixels. The view writes its current state (open floor, selection, camera range,
object ids present) to a data attribute on its host element.

- Browser test, extending `scripts/tests/departments-browser.mjs`: the view mounts and reports the
  floor's offices; dragging and the zoom buttons change the reported camera and stay in bounds;
  the lift changes floor and URL; Back restores the floor; selecting a desk through the list loads
  the inspector; an unreadable desk has no link; a refresh keeps camera and selection.
- Page tests in Rust for the list fallback, the data block and the links.
- `npm run check:css` if styles change.
- The content policy test still passes unchanged, and the model-loading test of 02A.4 passes
  under it.
- The model inventory test of 02A.3, with the file and byte limits.
