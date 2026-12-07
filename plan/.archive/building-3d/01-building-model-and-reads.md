# 01 Building model and reads

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome

The server can answer two questions for a viewer: where every visible department sits in the
building, and what is on one floor. Both are bounded, follow the workspace's authority, and are
tested without a browser. First of four batches; see the [README](README.md).

## Where it stands

- `DepartmentWorkspace` (`src/application/department_workspace/mod.rs`) already produces the
  viewer's scope (`scope`, with `visible()` departments and `inspects(department)`), the department
  cards (`listing`) and a selected department's `snapshot` with its desks.
- A desk row carries `readable`: the map draws an unreadable desk as plain text, not a link
  (`owned_desks`, `src/adapters/http/pages/department_workspace/map.rs`).
- `DepartmentView` (`src/application/department_workspace/request.rs`) has `Map` and `Directory`.
- A desk runs a workflow through `workflow_bindings`. A published version lists the agents it uses
  in `workflow_versions.agent_ids`, which the run list already filters on.
- `ThreadActivity::from_run` (`src/domain/entities/thread_activity.rs`) maps a run's state and
  waiting reason to queued, working, awaiting review, needs attention, waiting or failed.

## Batch 01A Layout

A pure function in the application layer turns the viewer's visible departments into positions.
It reads no database and takes no clock.

1. **Order.** Walk the department tree depth first: a department, then its sub-departments.
   Siblings are ordered by creation time, then id. Names never affect order, so a rename moves
   nothing.
2. **Lobby.** The root department is the ground floor. Its own desks stand in the lobby.
3. **Floors.** Every other department takes the next office in walk order. A floor holds
   `OFFICES_PER_FLOOR` (8) offices; the next office starts a new floor. A floor is named after the
   top-level departments that have offices on it.
4. **Archived departments keep their office**, shown dark, so archiving moves nothing.
5. **The layout covers only what the viewer can see.** A hidden department leaves no gap, because
   a gap would reveal that it exists. Floor numbers can therefore differ between two viewers.
6. **Inside a floor**, offices line both sides of one hallway, four a side, with the lifts and a
   lounge at one end. Inside an office, desks, seats, the lead and props take fixed slots in a
   stable order (creation time, then id).
7. **Decoration is a function of ids.** Each plant and artwork is chosen from a hash of the
   department id and its slot. Nothing about decoration is stored.

The result names floors, offices and slots by index. It holds no pixel or 3D coordinate: the scene
in batch 2 decides sizes and shapes.

## Batch 01B Floor projection

One read returns everything on one floor for one viewer.

1. **Offices.** For each department on the floor: id, name, kind (standing or goal), target date,
   icon, archived, lead, and whether the viewer inspects it.
2. **Desks.** The department's directly owned desks, at most `OFFICE_DESK_LIMIT` (6), each with
   `readable`. More desks are reported as a count that links to the detail page's Desks tab.
3. **Seats.** For each desk, the agents of the workflow version active on it, at most
   `DESK_SEAT_LIMIT` (3) with a count of the rest. An agent's name and avatar follow what the
   workspace already shows for members.
4. **People.** The department's person members, at most the existing `MEMBER_PREVIEW`, for the
   figures standing in the office. The lead stands at the head desk, person or agent.
5. **Props.** Whether the unit owns knowledge, connections or skills, so the office shows a
   bookshelf, a server rack or a cabinet. Use the unit-resource reads that already exist; confirm
   them at the start of this batch, and drop a prop that has no bounded read. Add no table.
6. **Work**, only where the viewer inspects the department and can read the desk: per desk, the
   number of open runs in each `ThreadActivity` state, and per seat, whether an open run on that
   desk uses that agent's version. Everyone else receives structure only, as on the map.
7. **Counts** for the floor and the building: offices, distinct agents, seats, people, and open
   work the viewer may inspect. Agents and seats are two numbers (decision 6).

Read a floor in a fixed number of queries, never one per office or per desk. A new statement that
reads `workflow_runs` gets a query-plan check beside `scripts/tests/run-list-query-plan.py`.

## Batch 01C Contract

1. Add `Building` to `DepartmentView`, with `floor` as URL state beside the existing view, window
   and selected department. A direct load, a refresh and Back/Forward reproduce the same floor.
   Selecting a department that sits on another floor opens that floor.
2. The page carries the building summary (floor names and counts for the lift) and the open
   floor's projection as one JSON document in a non-executable data block. The content policy
   already allows that.
3. The JSON uses ids and enumerated strings only. It carries no HTML and no colour.

## Focused checks

- Unit tests of the layout: a rename moves nothing; a new last sibling moves only what follows;
  a new middle sibling moves later offices up; archiving moves nothing; a ninth office starts a new
  floor; hiding a department closes the gap; decoration is stable for the same ids.
- Database-backed tests of the projection: a plain member receives structure and no work; a manager
  receives work only for desks they can read in departments they manage; an unreadable desk is
  present and marked; another company's floor is refused; the limits cap desks and seats and report
  the remainder; agents and seats are counted separately when one agent serves two desks.
- The query-plan check for any new read on runs.
- `cargo fmt --check` and offline compilation of the touched crates.
