//! Skills, desks and rooms: identity by slug, ownership (02A.4–5), stated settings compared as
//! export writes them, and a room's roster replaced when stated.
use uuid::Uuid;

use super::bindings::Desk;
use super::{Phase, Planner, text};
use crate::application::blueprint::document::{DeskSpec, RoomSpec, SkillSpec, UnitSpec};
use crate::application::blueprint::export;
use crate::application::blueprint::operation::{
    Authority, Change, ChannelChanges, ChannelRef, ChannelSettings, NewSkill, Operation,
    PrincipalRef, RefusalCode, SkillChanges, SkillRef, UnitRef,
};
use crate::application::ports::blueprint::{AddressTarget, ChannelRecord, PlanUnit};
use crate::entities::channel::ChannelKind;
use crate::entities::department::DepartmentId;
use crate::entities::value_objects::ChannelSlug;

impl<'a> Planner<'a> {
    pub(super) fn skill(&mut self, spec: &'a SkillSpec, unit: &UnitRef, path: &str) {
        let Some(live) = self.index.skills.get(spec.slug.as_str()).copied() else {
            let mut missing = false;
            for (field, value) in [
                ("name", &spec.name),
                ("description", &spec.description),
                ("instructions", &spec.instructions),
            ] {
                if value.as_deref().is_none_or(str::is_empty) {
                    self.refuse(
                        RefusalCode::Invalid,
                        format!("{path}.{field}"),
                        format!("a new skill states its {field}"),
                    );
                    missing = true;
                }
            }
            if missing {
                return;
            }
            self.doc_skills.insert(
                spec.slug.as_str(),
                (unit.clone(), SkillRef::New(spec.slug.clone())),
            );
            self.push(
                Phase::Skill,
                Operation::CreateSkill(NewSkill {
                    unit: unit.clone(),
                    slug: spec.slug.clone(),
                    name: spec.name.clone().unwrap_or_default(),
                    description: spec.description.clone().unwrap_or_default(),
                    instructions: spec.instructions.clone().unwrap_or_default(),
                    required_tools: sorted(spec.required_tools.clone().unwrap_or_default()),
                }),
                Authority::Unit(unit.clone()),
            );
            return;
        };
        if !self.owned_here(live.record.unit, unit, "skill", &spec.slug, path) {
            return;
        }
        self.doc_skills.insert(
            spec.slug.as_str(),
            (unit.clone(), SkillRef::Existing(live.id)),
        );
        let record = &live.record;
        let changes = SkillChanges {
            name: spec
                .name
                .as_ref()
                .and_then(|name| Change::of(record.name.clone(), name.clone())),
            description: spec
                .description
                .as_ref()
                .and_then(|value| Change::of(record.description.clone(), value.clone())),
            instructions: spec
                .instructions
                .as_ref()
                .and_then(|value| Change::of(record.instructions.clone(), value.clone())),
            required_tools: spec.required_tools.as_ref().and_then(|tools| {
                Change::of(sorted(record.required_tools.clone()), sorted(tools.clone()))
            }),
        };
        if !changes.is_empty() {
            self.push(
                Phase::Skill,
                Operation::UpdateSkill {
                    skill: live.id,
                    changes,
                },
                Authority::Unit(unit.clone()),
            );
        }
    }

    /// The unit's own desk (01 decision 8): the root has none; a unit this plan creates gets it
    /// with its creation.
    pub(super) fn own_desk(
        &mut self,
        spec: &UnitSpec,
        unit: &UnitRef,
        live: Option<&PlanUnit>,
        path: &str,
    ) {
        let Some(desk) = &spec.desk else {
            return;
        };
        let at = format!("{path}.desk");
        let Some(live) = live else {
            self.free_aliases(
                desk.slug.iter().chain(desk.aliases.iter().flatten()),
                None,
                &at,
            );
            self.push(
                Phase::Channel,
                Operation::SetUpOwnDesk {
                    unit: spec.slug.clone(),
                    slug: desk.slug.clone(),
                    settings: settings(desk),
                },
                Authority::Unit(unit.clone()),
            );
            let own = Desk {
                reference: ChannelRef::OwnDesk(spec.slug.clone()),
                live: None,
                unit,
            };
            self.bindings(desk, own, &at);
            return;
        };
        if live.department.is_root {
            self.refuse(RefusalCode::Invalid, at, "the company root has no own desk");
            return;
        }
        let Some(record) = live
            .own_desk
            .and_then(|desk| self.index.channels.get(&desk).copied())
        else {
            self.refuse(RefusalCode::Invalid, at, "this unit has no own desk");
            return;
        };
        self.free_aliases(
            desk.slug.iter().chain(desk.aliases.iter().flatten()),
            Some(record.channel.id),
            &at,
        );
        self.update_desk(desk, record, unit, &at);
        let own = Desk {
            reference: ChannelRef::Existing(record.channel.id),
            live: Some(record.channel.id),
            unit,
        };
        self.bindings(desk, own, &at);
    }

    /// A `desks` entry; the unit's own desk (`own`) is stated under `desk` (02 decision 2).
    pub(super) fn desk(&mut self, spec: &DeskSpec, unit: &UnitRef, own: Option<Uuid>, path: &str) {
        let Some(slug) = &spec.slug else {
            self.refuse(
                RefusalCode::Invalid,
                format!("{path}.slug"),
                "a desk states its slug",
            );
            return;
        };
        let Ok(existing) = self.channel(slug, ChannelKind::Desk, unit, path) else {
            return;
        };
        if existing.is_some_and(|record| Some(record.channel.id) == own) {
            self.refuse(
                RefusalCode::Conflict,
                format!("{path}.slug"),
                format!("`{slug}` is this unit's own desk; state it under `desk`"),
            );
            return;
        }
        self.free_aliases(
            spec.aliases.iter().flatten(),
            existing.map(|record| record.channel.id),
            path,
        );
        let desk = Desk {
            reference: existing.map_or_else(
                || ChannelRef::New(slug.clone()),
                |record| ChannelRef::Existing(record.channel.id),
            ),
            live: existing.map(|record| record.channel.id),
            unit,
        };
        match existing {
            Some(record) => self.update_desk(spec, record, unit, path),
            None if spec.name.as_deref().is_none_or(str::is_empty) => self.refuse(
                RefusalCode::Invalid,
                format!("{path}.name"),
                "a new desk states its name",
            ),
            None => self.push(
                Phase::Channel,
                Operation::CreateDesk {
                    unit: unit.clone(),
                    slug: slug.clone(),
                    settings: settings(spec),
                },
                Authority::Unit(unit.clone()),
            ),
        }
        self.bindings(spec, desk, path);
    }

    fn update_desk(&mut self, spec: &DeskSpec, record: &ChannelRecord, unit: &UnitRef, path: &str) {
        use crate::application::blueprint::document::DeskAccess;
        use crate::entities::learning::LearningMode;

        let changes = desk_changes(spec, record);
        if changes
            .access
            .as_ref()
            .is_some_and(|change| change.to == DeskAccess::Public)
            && self.inputs.desk_learning_modes.get(&record.channel.id) == Some(&LearningMode::Auto)
        {
            self.refuse(
                RefusalCode::Invalid,
                format!("{path}.access"),
                crate::application::learning::PUBLIC_DESK_AUTO_MESSAGE,
            );
            return;
        }
        if !changes.is_empty() {
            self.push(
                Phase::Channel,
                Operation::UpdateDesk {
                    desk: record.channel.id,
                    changes,
                },
                Authority::Unit(unit.clone()),
            );
        }
    }

    pub(super) fn room(&mut self, spec: &RoomSpec, unit: &UnitRef, path: &str) {
        let Ok(existing) = self.channel(&spec.slug, ChannelKind::Room, unit, path) else {
            return;
        };
        self.free_aliases(
            spec.aliases.iter().flatten(),
            existing.map(|record| record.channel.id),
            path,
        );
        let roster = spec
            .roster
            .as_ref()
            .map(|roster| self.principals(roster, &format!("{path}.roster")));
        let authority = Authority::Unit(unit.clone());
        let (room, live_roster) = match existing {
            Some(record) => {
                self.update_room(spec, record, roster.as_deref(), &authority);
                (
                    ChannelRef::Existing(record.channel.id),
                    record.roster.as_slice(),
                )
            }
            None if spec.name.as_deref().is_none_or(str::is_empty) => {
                self.refuse(
                    RefusalCode::Invalid,
                    format!("{path}.name"),
                    "a new room states its name",
                );
                return;
            }
            None => {
                self.push(
                    Phase::Channel,
                    Operation::CreateRoom {
                        unit: unit.clone(),
                        slug: spec.slug.clone(),
                        settings: ChannelSettings {
                            aliases: spec.aliases.clone().map(sorted),
                            name: spec.name.clone(),
                            description: spec.description.as_deref().and_then(text),
                            enabled: spec.enabled,
                            ..ChannelSettings::default()
                        },
                    },
                    authority.clone(),
                );
                (ChannelRef::New(spec.slug.clone()), &[][..])
            }
        };
        for principal in roster.into_iter().flatten() {
            let present =
                matches!(&principal, PrincipalRef::Existing(id) if live_roster.contains(id));
            if !present {
                self.push(
                    Phase::Channel,
                    Operation::AddRoomMember {
                        room: room.clone(),
                        principal,
                    },
                    authority.clone(),
                );
            }
        }
    }

    /// An existing room's changed settings and the members a stated roster drops.
    fn update_room(
        &mut self,
        spec: &RoomSpec,
        record: &ChannelRecord,
        roster: Option<&[PrincipalRef]>,
        authority: &Authority,
    ) {
        let changes = room_changes(spec, record);
        if !changes.is_empty() {
            self.push(
                Phase::Channel,
                Operation::UpdateRoom {
                    room: record.channel.id,
                    changes,
                },
                authority.clone(),
            );
        }
        let Some(roster) = roster else {
            return;
        };
        let mut gone: Vec<_> = record
            .roster
            .iter()
            .filter(|member| {
                self.removable(**member) && !roster.contains(&PrincipalRef::Existing(**member))
            })
            .copied()
            .collect();
        gone.sort();
        for principal in gone {
            self.push(
                Phase::Channel,
                Operation::RemoveRoomMember {
                    room: record.channel.id,
                    principal,
                },
                authority.clone(),
            );
        }
    }

    /// The existing desk or room at `slug`, `Ok(None)` when nothing has the address, `Err` when it
    /// was refused.
    fn channel(
        &mut self,
        slug: &ChannelSlug,
        kind: ChannelKind,
        unit: &UnitRef,
        path: &str,
    ) -> Result<Option<&'a ChannelRecord>, ()> {
        let at = format!("{path}.slug");
        match self.index.addresses.get(slug.as_str()).copied() {
            None => Ok(None),
            Some(AddressTarget::Channel {
                channel,
                primary: true,
            }) => {
                let Some(record) = self.index.channels.get(&channel).copied() else {
                    self.refuse(
                        RefusalCode::Invalid,
                        at,
                        "the channel was not read; plan again",
                    );
                    return Err(());
                };
                if record.channel.kind != kind {
                    self.refuse(
                        RefusalCode::Conflict,
                        at,
                        format!(
                            "`{slug}` is a {} here, not a {}",
                            label(record.channel.kind),
                            label(kind)
                        ),
                    );
                    return Err(());
                }
                let what = label(kind);
                if self.owned_here(record.channel.department_id, unit, what, slug, path) {
                    Ok(Some(record))
                } else {
                    Err(())
                }
            }
            Some(AddressTarget::Channel { .. }) => {
                self.refuse(
                    RefusalCode::Conflict,
                    at,
                    format!("`{slug}` is an alias of another desk or room"),
                );
                Err(())
            }
            Some(_) => {
                self.refuse(
                    RefusalCode::Conflict,
                    at,
                    format!("`{slug}` is the address of a person or agent"),
                );
                Err(())
            }
        }
    }

    /// Whether `owner` is the unit stating the entity; otherwise refused as outside the target or
    /// as a move (02A.4–5).
    fn owned_here(
        &mut self,
        owner: DepartmentId,
        unit: &UnitRef,
        what: &str,
        slug: &str,
        path: &str,
    ) -> bool {
        if UnitRef::Existing(owner.as_uuid()) == *unit {
            return true;
        }
        let (code, message) = if self.index.inside_target(owner) {
            (
                RefusalCode::MoveUnsupported,
                format!("the {what} `{slug}` belongs to another unit; moves stay in the product"),
            )
        } else {
            (
                RefusalCode::OutsideTarget,
                format!("the {what} `{slug}` belongs to a unit outside the target"),
            )
        };
        self.refuse(code, format!("{path}.slug"), message);
        false
    }

    /// Each address must be free or already this channel's own.
    fn free_aliases<'s>(
        &mut self,
        slugs: impl Iterator<Item = &'s ChannelSlug>,
        own: Option<Uuid>,
        path: &str,
    ) {
        for slug in slugs {
            match self.index.addresses.get(slug.as_str()) {
                None => {}
                Some(AddressTarget::Channel { channel, .. }) if Some(*channel) == own => {}
                Some(_) => self.refuse(
                    RefusalCode::Conflict,
                    path,
                    format!("`{slug}` is already the address of something else"),
                ),
            }
        }
    }
}

fn label(kind: ChannelKind) -> &'static str {
    match kind {
        ChannelKind::Desk => "desk",
        ChannelKind::Room => "room",
    }
}

fn sorted<T: Ord>(mut values: Vec<T>) -> Vec<T> {
    values.sort();
    values
}

fn settings(desk: &DeskSpec) -> ChannelSettings {
    ChannelSettings {
        aliases: desk.aliases.clone().map(sorted),
        name: desk.name.clone(),
        description: desk.description.as_deref().and_then(text),
        access: desk.access,
        allowlist: desk.allowlist.clone().map(sorted),
        enabled: desk.enabled,
        third_parties: desk.third_parties,
    }
}

/// The stated desk settings that differ from the live desk, compared as export writes it.
fn desk_changes(stated: &DeskSpec, record: &ChannelRecord) -> ChannelChanges {
    let live = export::desk(record);
    ChannelChanges {
        slug: stated
            .slug
            .as_ref()
            .and_then(|slug| Change::of(record.channel.slug.clone(), slug.clone())),
        aliases: stated.aliases.as_ref().and_then(|aliases| {
            Change::of(
                sorted(live.aliases.clone().unwrap_or_default()),
                sorted(aliases.clone()),
            )
        }),
        name: stated
            .name
            .as_ref()
            .and_then(|name| Change::of(record.channel.name.clone(), name.clone())),
        description: stated
            .description
            .as_deref()
            .and_then(|value| Change::of(record.channel.description.clone(), text(value))),
        access: stated
            .access
            .and_then(|access| Change::of(live.access.unwrap_or(access), access)),
        allowlist: stated.allowlist.as_ref().and_then(|allowlist| {
            Change::of(
                sorted(live.allowlist.clone().unwrap_or_default()),
                sorted(allowlist.clone()),
            )
        }),
        enabled: stated
            .enabled
            .and_then(|enabled| Change::of(record.channel.enabled, enabled)),
        third_parties: stated
            .third_parties
            .and_then(|third| Change::of(record.channel.add_3rd_party, third)),
    }
}

fn room_changes(stated: &RoomSpec, record: &ChannelRecord) -> ChannelChanges {
    let channel = &record.channel;
    ChannelChanges {
        aliases: stated.aliases.as_ref().and_then(|aliases| {
            Change::of(sorted(channel.alias_slugs.clone()), sorted(aliases.clone()))
        }),
        name: stated
            .name
            .as_ref()
            .and_then(|name| Change::of(channel.name.clone(), name.clone())),
        description: stated
            .description
            .as_deref()
            .and_then(|value| Change::of(channel.description.clone(), text(value))),
        enabled: stated
            .enabled
            .and_then(|enabled| Change::of(channel.enabled, enabled)),
        ..ChannelChanges::default()
    }
}
