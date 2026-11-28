## Gate 09R-P02-D1 r3 — correction to r2 (2026-11-25)

r2 stands except: **F6** (`09R-P02-D1-R2-N1`) — the single ordered principal acquisition stays `FOR SHARE`
(as `hold_principal_settings` takes it today, `inbound_target.rs:96-98`), for the whole id list (direct targets,
relay principals, addressees). A principal's `settings_revision` moves through non-key updates (agent rename
`agent.rs:310-316`, the address trigger), which `FOR KEY SHARE` would not block; `FOR SHARE` holds every compared
revision still until commit. Ordering against the address trigger's id-ordered `FOR UPDATE` loop is unchanged (one
statement, id order), so no cycle. Wherever r1/r2 say "`FOR KEY SHARE`" for principals in the commit, read
`FOR SHARE`. (The addressee guard's `room_members` row lock stays `FOR KEY SHARE`: it only needs the row to exist.)
