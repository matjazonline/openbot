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

1. Vendor three.js as one pinned, versioned module file under `assets/`, the way htmx is vendored.
   The concept renders used 0.170.0; pin the current release at implementation time. Load it only
   on the Building view, as a module script. No CDN, no bundler, no second package.
2. Split the browser code in two modules:
   - **Scene kit**: every shape, colour, light and size. Offices, desks, agents, people, outside
     workers, plants, artwork, lifts, storeys, the island and the sky.
   - **Building view**: reads the JSON, asks the kit for objects, places them, and owns the camera,
     picking, selection and updates.
   The user will revise the design (README decision 5). That revision must be a change to the scene
   kit alone. `plan/building-3d/renders/world.js` is the starting point for the kit's shapes.
3. Build every shape in code with flat colours. Load no model, texture, worker or WebAssembly. If
   the later design needs any of them, that is a deliberate change to the content policy, decided
   then, with its own test.
4. Follow the application's light and dark theme through two palettes in the kit. The renders show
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

## Focused checks

Assert state, never pixels. The view writes its current state (open floor, selection, camera range,
object ids present) to a data attribute on its host element.

- Browser test, extending `scripts/tests/departments-browser.mjs`: the view mounts and reports the
  floor's offices; dragging and the zoom buttons change the reported camera and stay in bounds;
  the lift changes floor and URL; Back restores the floor; selecting a desk through the list loads
  the inspector; an unreadable desk has no link; a refresh keeps camera and selection.
- Page tests in Rust for the list fallback, the data block and the links.
- `npm run check:css` if styles change.
- The content policy test still passes unchanged.
