//! Agents (02B.1, 02C.1; gate r2.2, r2.5, r2.7): resolved after the walk, when every placement
//! the plan adds or removes is known. Each resource an agent's operation sets must be in its reach
//! at the point that operation runs (a create: its creation unit's chain; an update: its
//! placements after the plan's additions, before its removals) and in its final reach, which
//! every later use checks.
use std::collections::HashSet;

use super::{AgentJob, Phase, PlacementKey, Planner, text};
use crate::application::blueprint::document::{
    AgentModel, AgentSpec, GrantSource, HttpGrant, McpGrant, PinnedModel, ToolGrant,
};
use crate::application::blueprint::operation::{
    AgentChanges, AgentKey, Authority, Change, NewAgent, Operation, PrincipalRef, RefusalCode,
    ResolvedTool, SkillRef, UnitRef,
};
use crate::application::ports::blueprint::{BindingRecord, PlanAgent};
use crate::entities::agent_capability::AgentToolAlias;
use crate::entities::department::DepartmentId;
use crate::entities::value_objects::SkillSlug;

/// What the document says about the model, resolved.
enum Model {
    Unstated,
    /// `default`, resolved to the pair the unit's default chain gives now.
    Default(PinnedModel),
    Pinned(PinnedModel),
}

struct Resolved {
    model: Model,
    tools: Option<Vec<ResolvedTool>>,
    skills: Option<Vec<SkillRef>>,
}

struct Reach {
    point: HashSet<UnitRef>,
    end: HashSet<UnitRef>,
    /// The plan removes one of the agent's placements, or moves it from its home, so its unstated
    /// resources are checked too.
    narrowed: bool,
}

impl<'a> Planner<'a> {
    pub(super) fn resolve_agents(&mut self) {
        for job in std::mem::take(&mut self.jobs) {
            self.agent(job);
        }
    }

    fn agent(&mut self, job: AgentJob<'a>) {
        let AgentJob {
            spec,
            unit,
            path,
            existing,
        } = job;
        let reach = self.agent_reach(existing, &unit, spec);
        let Some(resolved) = self.resolve(spec, existing, &unit, &reach, &path) else {
            return;
        };
        let Some(agent) = existing else {
            self.create_agent(spec, unit, &path, resolved);
            return;
        };
        if reach.narrowed {
            self.unstated_resources(
                agent,
                spec.model.is_none(),
                spec.tools.is_none(),
                spec.skills.is_none(),
                &reach,
                &path,
            );
        }
        let changes = agent_changes(spec, agent, resolved);
        if !changes.is_empty() {
            let record = &agent.record;
            self.push(
                Phase::UpdateAgent,
                Operation::UpdateAgent {
                    agent: AgentKey {
                        agent: record.id,
                        principal: record.principal,
                    },
                    changes,
                },
                Authority::Agent(record.id),
            );
        }
    }

    /// The model, tools and skills the document states, each checked before any refusal stops
    /// the agent (02C.2); `None` when any was refused.
    fn resolve(
        &mut self,
        spec: &AgentSpec,
        existing: Option<&PlanAgent>,
        unit: &UnitRef,
        reach: &Reach,
        path: &str,
    ) -> Option<Resolved> {
        let model = self.model(spec.model.as_ref(), existing.is_none(), unit, reach, path);
        let tools = spec
            .tools
            .as_ref()
            .map(|tools| self.tools(tools, existing, reach, path));
        let skills = spec
            .skills
            .as_ref()
            .map(|skills| self.skills(skills, reach, path));
        Some(Resolved {
            model: model?,
            tools: tools.map_or(Some(None), |tools| tools.map(Some))?,
            skills: skills.map_or(Some(None), |skills| skills.map(Some))?,
        })
    }

    fn create_agent(&mut self, spec: &AgentSpec, unit: UnitRef, path: &str, resolved: Resolved) {
        let Some(name) = spec.name.clone().filter(|name| !name.is_empty()) else {
            self.refuse(
                RefusalCode::Invalid,
                format!("{path}.name"),
                "a new agent states its name",
            );
            return;
        };
        // A create resolves an unstated model to the default, so it is never `Unstated`.
        let (Model::Default(model) | Model::Pinned(model)) = resolved.model else {
            return;
        };
        self.push(
            Phase::CreateAgent,
            Operation::CreateAgent(NewAgent {
                unit: unit.clone(),
                slug: spec.slug.clone(),
                name,
                description: spec.description.as_deref().and_then(text),
                prompt: spec.prompt.as_deref().and_then(text),
                model,
                native_permissions: spec.native_permissions,
                open_to_public: spec.open_to_public,
                tools: resolved.tools.unwrap_or_default(),
                skills: resolved.skills.unwrap_or_default(),
            }),
            Authority::Unit(unit),
        );
    }

    fn agent_reach(&self, existing: Option<&PlanAgent>, unit: &UnitRef, spec: &AgentSpec) -> Reach {
        let principal = existing.map_or_else(
            || PrincipalRef::NewAgent(spec.slug.clone()),
            |agent| PrincipalRef::Existing(agent.record.principal),
        );
        let mut live: Vec<PlacementKey> = existing
            .into_iter()
            .flat_map(|agent| &agent.placements)
            .map(|placement| PlacementKey {
                unit: UnitRef::Existing(placement.unit.as_uuid()),
                role: placement.role,
            })
            .collect();
        if existing.is_none() {
            // The create places it in its unit.
            live.push(PlacementKey {
                unit: unit.clone(),
                role: None,
            });
        }
        let (added, removed) = self
            .placements
            .get(&principal)
            .map_or((&[][..], &[][..]), |delta| {
                (delta.added.as_slice(), delta.removed.as_slice())
            });
        // A membership the plan adds moves the agent: its old home no longer counts (02A.1).
        let moves = added.iter().any(|key| key.role.is_none());
        let kept: Vec<&PlacementKey> = live
            .iter()
            .filter(|key| !(moves && key.role.is_none()))
            .chain(added)
            .collect();
        let point = if existing.is_some() {
            self.reach(kept.iter().map(|key| &key.unit))
        } else {
            self.reach(std::iter::once(unit))
        };
        let end = self.reach(
            kept.iter()
                .filter(|key| !removed.contains(key))
                .map(|key| &key.unit),
        );
        // A move away from the old home narrows as a removal does.
        let left_home = moves
            && live
                .iter()
                .any(|key| key.role.is_none() && !added.contains(key));
        Reach {
            point,
            end,
            narrowed: !removed.is_empty() || left_home,
        }
    }

    /// `None` when refused.
    fn model(
        &mut self,
        stated: Option<&AgentModel>,
        created: bool,
        unit: &UnitRef,
        reach: &Reach,
        path: &str,
    ) -> Option<Model> {
        let at = format!("{path}.model");
        match stated {
            None if !created => Some(Model::Unstated),
            None | Some(AgentModel::Default) => {
                let model = self
                    .chain_of(unit)
                    .into_iter()
                    .find_map(|unit| match unit {
                        UnitRef::Existing(id) => Some(
                            self.index
                                .defaults
                                .get(&DepartmentId::new(id))
                                .cloned()
                                .flatten(),
                        ),
                        UnitRef::New(_) => None,
                    })
                    .flatten();
                match model {
                    Some(model) => Some(Model::Default(model)),
                    None => {
                        self.refuse(
                            RefusalCode::UnknownReference,
                            at,
                            "no default model reaches this unit; state one",
                        );
                        None
                    }
                }
            }
            Some(AgentModel::Pinned(pinned)) => {
                let ready =
                    self.index.models.iter().find(|ready| {
                        ready.provider == pinned.provider && ready.model == pinned.model
                    });
                let Some(ready) = ready else {
                    self.refuse(
                        RefusalCode::UnknownReference,
                        at,
                        format!(
                            "`{}` of `{}` is not a model with a ready connection",
                            pinned.model, pinned.provider
                        ),
                    );
                    return None;
                };
                let owner = UnitRef::Existing(ready.unit.as_uuid());
                if !self.reached(&owner, reach, &at, "model connection") {
                    return None;
                }
                Some(Model::Pinned(pinned.clone()))
            }
        }
    }

    /// Each grant as the binding it becomes; `None` when any was refused.
    fn tools(
        &mut self,
        grants: &[ToolGrant],
        existing: Option<&PlanAgent>,
        reach: &Reach,
        path: &str,
    ) -> Option<Vec<ResolvedTool>> {
        let mut resolved: Vec<ResolvedTool> = Vec::with_capacity(grants.len());
        let mut refused = false;
        for (index, grant) in grants.iter().enumerate() {
            let at = format!("{path}.tools[{index}]");
            let Some(tool) = self.tool(grant, existing, reach, &at) else {
                refused = true;
                continue;
            };
            // A defaulted alias can repeat another grant's; the agent's tool names are unique.
            if resolved.iter().any(|other| other.alias() == tool.alias()) {
                self.refuse(
                    RefusalCode::Invalid,
                    format!("{at}.alias"),
                    format!(
                        "another tool of this agent is already named `{}`; give one an `alias`",
                        tool.alias().as_str()
                    ),
                );
                refused = true;
                continue;
            }
            resolved.push(tool);
        }
        (!refused).then_some(resolved)
    }

    fn tool(
        &mut self,
        grant: &ToolGrant,
        existing: Option<&PlanAgent>,
        reach: &Reach,
        at: &str,
    ) -> Option<ResolvedTool> {
        match &grant.source {
            GrantSource::Builtin(builtin) => {
                let alias = match &grant.alias {
                    Some(alias) => alias.clone(),
                    None => self.alias(builtin.0.name(), at)?,
                };
                Some(ResolvedTool::Builtin {
                    alias,
                    tool: builtin.0,
                })
            }
            GrantSource::Mcp(mcp) => self.mcp_tool(mcp, grant.alias.as_ref(), reach, at),
            GrantSource::Http(http) => self.http_tool(http, grant.alias.as_ref(), reach, at),
            GrantSource::Existing(alias) => self.kept_tool(alias, existing, reach, at),
        }
    }

    /// An `http` grant: a registered non-revoked operation on an enabled HTTP connection in reach.
    fn http_tool(
        &mut self,
        http: &HttpGrant,
        alias: Option<&AgentToolAlias>,
        reach: &Reach,
        at: &str,
    ) -> Option<ResolvedTool> {
        let Some(connection) = self.index.http.get(http.connection.as_str()).copied() else {
            self.refuse(
                RefusalCode::UnknownReference,
                format!("{at}.connection"),
                format!(
                    "no enabled HTTP connection `{}` this unit may use",
                    http.connection
                ),
            );
            return None;
        };
        let Some(operation) = connection
            .operations
            .iter()
            .find(|operation| **operation == http.operation)
        else {
            self.refuse(
                RefusalCode::UnknownReference,
                format!("{at}.operation"),
                format!(
                    "`{}` has no registered HTTP operation `{}`",
                    http.connection, http.operation
                ),
            );
            return None;
        };
        let owner = UnitRef::Existing(connection.unit.as_uuid());
        if !self.reached(
            &owner,
            reach,
            &format!("{at}.connection"),
            "HTTP connection",
        ) {
            return None;
        }
        let alias = match alias {
            Some(alias) => alias.clone(),
            None => self.alias(operation.as_str(), at)?,
        };
        Some(ResolvedTool::Http {
            alias,
            connection: connection.id,
            operation: operation.clone(),
        })
    }

    /// An `mcp` grant: the connection's currently reviewed operation (01A.5, r2.7).
    fn mcp_tool(
        &mut self,
        mcp: &McpGrant,
        alias: Option<&AgentToolAlias>,
        reach: &Reach,
        at: &str,
    ) -> Option<ResolvedTool> {
        let Some(connection) = self.index.mcp.get(mcp.connection.as_str()).copied() else {
            self.refuse(
                RefusalCode::UnknownReference,
                format!("{at}.connection"),
                format!(
                    "no enabled MCP connection `{}` this unit may use",
                    mcp.connection
                ),
            );
            return None;
        };
        let Some(operation) = connection
            .operations
            .iter()
            .find(|operation| operation.name == mcp.operation)
        else {
            self.refuse(
                RefusalCode::UnknownReference,
                format!("{at}.operation"),
                format!(
                    "`{}` has no reviewed operation `{}`",
                    mcp.connection, mcp.operation
                ),
            );
            return None;
        };
        let owner = UnitRef::Existing(connection.unit.as_uuid());
        if !self.reached(&owner, reach, &format!("{at}.connection"), "MCP connection") {
            return None;
        }
        let alias = match alias {
            Some(alias) => alias.clone(),
            None => self.alias(operation.name.as_str(), at)?,
        };
        Some(ResolvedTool::Mcp {
            alias,
            connection: connection.id,
            operation: operation.name.clone(),
            reviewed_version: operation.version,
            remote_name: operation.remote_name.clone(),
        })
    }

    /// An `existing` grant: the agent's live binding with that alias, unchanged. One whose MCP
    /// connection was deleted or disabled is not read, so it does not resolve.
    fn kept_tool(
        &mut self,
        alias: &AgentToolAlias,
        existing: Option<&PlanAgent>,
        reach: &Reach,
        at: &str,
    ) -> Option<ResolvedTool> {
        let live = existing.and_then(|agent| {
            live_tools(agent)
                .into_iter()
                .find(|tool| tool.alias() == alias)
        });
        let Some(tool) = live else {
            self.refuse(
                RefusalCode::UnknownReference,
                at,
                format!("this agent has no tool `{}` to keep", alias.as_str()),
            );
            return None;
        };
        // A workflow tool is reached company-wide, as the owner checks it (no unit).
        let Some((owner, what)) = self.connection_unit(&tool) else {
            return Some(tool);
        };
        let Some(owner) = owner else {
            self.refuse(
                RefusalCode::UnknownReference,
                at,
                format!(
                    "the {what} behind `{}` is deleted or disabled",
                    alias.as_str()
                ),
            );
            return None;
        };
        let owner = UnitRef::Existing(owner.as_uuid());
        self.reached(&owner, reach, at, what).then_some(tool)
    }

    fn alias(&mut self, name: &str, at: &str) -> Option<AgentToolAlias> {
        match AgentToolAlias::parse(name) {
            Ok(alias) => Some(alias),
            Err(error) => {
                self.refuse(RefusalCode::Invalid, format!("{at}.alias"), error);
                None
            }
        }
    }

    fn skills(&mut self, slugs: &[SkillSlug], reach: &Reach, path: &str) -> Option<Vec<SkillRef>> {
        let mut resolved = Vec::with_capacity(slugs.len());
        let mut refused = false;
        for (index, slug) in slugs.iter().enumerate() {
            let at = format!("{path}.skills[{index}]");
            let found = match self.doc_skills.get(slug.as_str()) {
                Some((owner, skill)) => Some((owner.clone(), skill.clone())),
                None => self.index.skills.get(slug.as_str()).map(|skill| {
                    (
                        UnitRef::Existing(skill.record.unit.as_uuid()),
                        SkillRef::Existing(skill.id),
                    )
                }),
            };
            let Some((owner, skill)) = found else {
                self.refuse(
                    RefusalCode::UnknownReference,
                    at,
                    format!("no skill `{slug}`"),
                );
                refused = true;
                continue;
            };
            if self.reached(&owner, reach, &at, "skill") {
                resolved.push(skill);
            } else {
                refused = true;
            }
        }
        (!refused).then_some(resolved)
    }

    /// When the plan removes a placement, the resources the document leaves unstated must still be
    /// in the final reach.
    fn unstated_resources(
        &mut self,
        agent: &PlanAgent,
        model: bool,
        tools: bool,
        skills: bool,
        reach: &Reach,
        path: &str,
    ) {
        if tools {
            for tool in live_tools(agent) {
                if let Some((Some(owner), what)) = self.connection_unit(&tool)
                    && !reach.end.contains(&UnitRef::Existing(owner.as_uuid()))
                {
                    self.refuse(
                        RefusalCode::UnknownReference,
                        format!("{path}.tools"),
                        format!(
                            "after this plan the {what} behind `{}` is outside this agent's reach",
                            tool.alias().as_str()
                        ),
                    );
                }
            }
        }
        if model
            && let Some((provider, name)) = &agent.record.model
            && let Some(ready) = self
                .index
                .models
                .iter()
                .find(|ready| &ready.provider == provider && &ready.model == name)
            && !reach.end.contains(&UnitRef::Existing(ready.unit.as_uuid()))
        {
            self.refuse(
                RefusalCode::UnknownReference,
                format!("{path}.model"),
                format!("after this plan the model `{name}` of `{provider}` is outside this agent's reach"),
            );
        }
        if skills {
            for (slug, skill) in agent.record.skills.iter().zip(&agent.skills) {
                if !reach.end.contains(&UnitRef::Existing(skill.unit.as_uuid())) {
                    let label = if skill.access_level <= self.inputs.actor_level {
                        format!("skill `{slug}`")
                    } else {
                        "restricted skill".into()
                    };
                    self.refuse(
                        RefusalCode::UnknownReference,
                        format!("{path}.skills"),
                        format!("after this plan the {label} is outside this agent's reach"),
                    );
                }
            }
        }
    }

    /// The unit owning the connection behind a live MCP or HTTP tool (`None` inside when it is
    /// deleted or disabled) and what it is; `None` for a tool no unit owns.
    fn connection_unit(&self, tool: &ResolvedTool) -> Option<(Option<DepartmentId>, &'static str)> {
        match tool {
            ResolvedTool::Mcp { connection, .. } => Some((
                self.index.mcp_by_id.get(connection).map(|row| row.unit),
                "MCP connection",
            )),
            ResolvedTool::Http { connection, .. } => Some((
                self.index.http_by_id.get(connection).map(|row| row.unit),
                "HTTP connection",
            )),
            ResolvedTool::Kept { .. } | ResolvedTool::Builtin { .. } => None,
        }
    }

    /// `owner` in both the point and the final reach; refused otherwise.
    fn reached(&mut self, owner: &UnitRef, reach: &Reach, at: &str, what: &str) -> bool {
        if reach.point.contains(owner) && reach.end.contains(owner) {
            return true;
        }
        self.refuse(
            RefusalCode::UnknownReference,
            at,
            format!("this {what} is outside this agent's reach"),
        );
        false
    }
}

/// The stated agent fields that differ from the live agent.
fn agent_changes(spec: &AgentSpec, agent: &PlanAgent, resolved: Resolved) -> AgentChanges {
    let record = &agent.record;
    let live_model = record.model.as_ref().map(|(provider, model)| PinnedModel {
        provider: provider.clone(),
        model: model.clone(),
    });
    AgentChanges {
        name: spec
            .name
            .as_ref()
            .and_then(|name| Change::of(record.name.clone(), name.clone())),
        description: spec
            .description
            .as_deref()
            .and_then(|value| Change::of(record.description.clone(), text(value))),
        prompt: spec
            .prompt
            .as_deref()
            .and_then(|value| Change::of(record.system_prompt.clone(), text(value))),
        model: match resolved.model {
            Model::Unstated => None,
            // r2.2: equal when unset or already the pair `default` resolves to now.
            Model::Default(model)
                if live_model.is_none() || live_model.as_ref() == Some(&model) =>
            {
                None
            }
            Model::Default(model) | Model::Pinned(model) => Change::of(live_model, Some(model)),
        },
        tools: resolved
            .tools
            .and_then(|tools| Change::of(live_tools(agent), tools)),
        skills: resolved.skills.and_then(|skills| {
            let live = agent
                .skills
                .iter()
                .map(|skill| SkillRef::Existing(skill.id))
                .collect();
            Change::of(live, skills)
        }),
        open_to_public: spec
            .open_to_public
            .and_then(|open| Change::of(record.open_to_public, open)),
        native_permissions: spec
            .native_permissions
            .and_then(|permissions| Change::of(record.native_permissions, permissions)),
    }
}

/// The agent's draft bindings as resolved tools, in its order.
fn live_tools(agent: &PlanAgent) -> Vec<ResolvedTool> {
    agent
        .record
        .bindings
        .iter()
        .map(|binding| match binding {
            BindingRecord::Builtin { alias, tool } => ResolvedTool::Builtin {
                alias: alias.clone(),
                tool: *tool,
            },
            BindingRecord::Mcp {
                alias,
                operation,
                connection_id,
                reviewed_version,
                remote_name,
                ..
            } => ResolvedTool::Mcp {
                alias: alias.clone(),
                connection: *connection_id,
                operation: operation.clone(),
                reviewed_version: *reviewed_version,
                remote_name: remote_name.clone(),
            },
            BindingRecord::Http {
                alias,
                operation,
                connection_id,
                ..
            } => ResolvedTool::Http {
                alias: alias.clone(),
                connection: *connection_id,
                operation: operation.clone(),
            },
            BindingRecord::Workflow { alias, binding } => ResolvedTool::Kept {
                alias: alias.clone(),
                binding: *binding,
            },
        })
        .collect()
}
