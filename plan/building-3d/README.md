# Building view: the company as a 3D building

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Status: proposed, 2026-11-29. This is an implementation plan; nothing in it is implemented. It
adds a third view to the Departments workspace of [ui-department](../.archive/ui-department/README.md) and
depends on that workspace as it stands on main. To learn what has landed, read
[`docs/departments.md`](../../docs/departments.md), not the status lines of other plans.

## Outcome

The Departments workspace gains a **Building** view beside Map and Directory. The company is a
building. Each department is an office, offices sit on floors, and floors stack: a small company is
a low block and a large one is a tower. A person can drag the plan, zoom from the whole tower down
to one office, pick a floor from a lift, and watch work happen: desks light up, agents carry
requests along the hallway, and outside workers pass through.

| Image | Shows |
| --- | --- |
| [1: the building grows](mockups/1-growth.jpg) | 3, 9 and 33 floors; which departments hold which floors |
| [2: pick a floor](mockups/2-pick-a-floor.jpg) | The building opened at one floor; the lift |
| [3: one floor](mockups/3-floor.jpg) | Eight offices on a hallway, lounge, meeting room, who is who |
| [4: inside an office](mockups/4-office.jpg) | What each kind of movement and light means |
| [5: in the app](mockups/5-in-the-app.jpg) | The view inside the Departments workspace |

**The visual design is provisional.** The user will revise the look of these renders later
(decision 5). The images fix what is shown and how it behaves, not colours, models or lighting.
Names, people and numbers in them are illustrative. Meeting rooms appear in image 3 but are out of
scope until [09-rooms](../.archive/departments/09-rooms/README.md) exists.

The images are real three.js renders. Furniture, robots, people, trees, rocks, clouds and the crane
are free low-poly models from [polyfork.dev](https://polyfork.dev/assets). Storeys, walls, floors,
islands, sky and panels are drawn in code. To redraw them after a design change:

```
npm install --no-save three@0.170.0
node plan/building-3d/renders/shoot.cjs        # or: shoot.cjs 3 4
```

`renders/world.js` builds the scenes and names every model it uses, `renders/render.html` holds the
panel styles, and the script writes `mockups/*.jpg`. On first run the script fetches the named
models into `renders/models/`, which is not committed. This tool is for the plan only and is not
shipped.

## User decisions (2026-11-29)

1. **A building that grows upward.** A floor holds a fixed maximum number of offices. When the top
   floor fills, a floor is added, up to a skyscraper.
2. **Grouped.** A department sits beside its sub-departments, on neighbouring offices and floors.
   Adding an office in the middle moves the later ones up. Rejected: always placing new offices on
   the top floor, which never moves anything but scatters a department.
3. **Only outside workers walk around.** People who walk are maintenance workers, cleaners and
   couriers. They belong to nobody in the company and appear only in hallways. Company people stay
   in their offices. Agents may walk the hallways.
4. **Movable and alive.** The plan pans by dragging and zooms in and out. It is not a fixed picture.
5. **Low-poly 3D.** Floating islands at dusk, dark glass panels joined by glowing lines, after the
   reference image the user supplied. The design of the renders will be updated later. First
   update, same day: the scenes are furnished with models from polyfork.dev. Second update,
   2026-12-04: the building exterior and interiors are styled after the Chrysler Building in Art
   Deco limestone, dark granite, brushed brass and Nirosta stainless steel — with stepped setbacks,
   corner eagle gargoyles, a terraced sunburst crown with glowing triangular windows, and a spire.
6. **Seats.** Agents and desks are many-to-many, so an agent is drawn once at every desk that uses
   it: one seat per desk-and-agent pair, the same character each time. The floor shows the number
   of distinct agents and the number of seats as two separate counts.
7. **Live updates from the existing pipeline.** Database notifications, the single listener, the
   in-process broadcast and server-sent events. The building page opens **one** stream of its own.
   Filtering by access and by view happens on the server; the browser only routes named events.
8. **HTTP/2 in production, and no refactor.** The streams other pages already open stay as they
   are. Production serves browsers over HTTP/2, so the per-site connection limit of HTTP/1.1 does
   not apply.

## Planning choices

These are choices of this plan, not user decisions. Change them freely before implementation.

- **Eight offices per floor**, as one constant. The sketches used eight; the user fixed only that
  the number is fixed.
- **The layout is computed, never drawn or stored.** No editor, no layout table, no migration. A
  drawn plan goes stale every time a department, desk or agent changes.
- **The server computes the layout** as a pure function and sends it as data; the browser draws it.
  The layout is tested in Rust without a browser, and the look can change without touching it.
- **Only the open floor is drawn in detail.** Other floors are plain storeys, so a tower costs the
  same to show as a small block.
- **three.js, pinned and vendored, loaded on this view only.** The ui-department plan refused any
  graph or UI framework. This plan adds exactly one library, on purpose: a hand-written 3D renderer
  would cost far more to build and keep. It is a few files of one release: the core, the glTF
  loader, and the two helpers the loader and rigged figures need.
- **Objects are Polyfork models, hosted by the application.** Furniture, agents, people and outside
  workers are glTF files from polyfork.dev, copied into `assets/` and served from there. Nothing is
  loaded from another site at run time. The models carry no textures and one vertex-coloured
  material, so they are expected to load under the content policy in
  `src/adapters/http/security.rs` unchanged; batch 2 proves it before building on it.
- **The building itself stays built in code**: storeys, walls, floors, windows, islands and sky.
  The catalogue has no floating island, and its office tower covers only 8 to 20 floors, which
  cannot show a 3-floor block or a 33-floor tower with department bands.
- **One robot for every agent**, tinted with its department's colour. Figures stand or walk. None
  sit, because the character models carry idle, walk and run only.
- **Licence of the models.** Polyfork offers each mesh file under CC BY 4.0 with a credit line, or
  under its own licence with no credit and no redistribution. Files committed to this repository
  are taken under CC BY 4.0, and the documentation carries the credit. Read
  https://polyfork.dev/licensing again when the files are vendored; this plan is not legal advice.
- **An agent's own inbox has no office.** The workspace already counts work on agents' direct
  addresses in no department. When [11-access-rules](../.archive/departments/11-access-rules/02-agent-home.md) gives
  each agent one home unit, the home office is the natural place for it.
- **Map and Directory stay** as the keyboard and screen-reader route to the same departments.

## Delivery order

| Batch | Document | Deliverable |
| --- | --- | --- |
| 1 | [Building model and reads](01-building-model-and-reads.md) | Layout function; bounded, authorized floor projection; data contract |
| 2 | [Scene and navigation](02-scene-and-navigation.md) | The view, pan and zoom, lift, selection, the swappable look |
| 3 | [Live updates and movement](03-live-updates-and-movement.md) | One stream, desk and seat lights, errands, wandering, outside workers |
| 4 | [Integration and verification](04-integration-and-verification.md) | Browser proof, HTTP/2 measurement, documentation, final full-suite gate |
| 5 | [Review fixes](05-review-fixes.md) | Stream sends every change and reads only the floor; browser has one owner per state; counts in SQL; final gate |

Run focused checks at each batch. Run the complete gate once after all batches, then rerun affected
checks after fixes. Do not mark a batch implemented from these images.

## Out of scope

- Meeting rooms, until rooms exist.
- A floorplan editor, saved camera positions, per-office themes or decoration choices.
- Showing which step of a run an agent is on. A seat lights for a whole open run (batch 3).
- Sitting figures, and recolouring a model beyond a single tint.
- Presence of company people. The application does not know whether a person is at their desk.
- Merging or changing the live streams of other pages.
