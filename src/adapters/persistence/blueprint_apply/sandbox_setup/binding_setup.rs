//! The additional per-binding setup facts the ordinary Blueprint leaves out.
use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    app_error::AppResult,
    application::{
        blueprint::document::TriggerSpec,
        ports::blueprint::{LiveBindingForm, UnitState},
        workflow::{
            WorkflowActor,
            channel_reply::{ChannelReplyContract, ConfigureChannelReply, ReplyApprovalPolicy},
        },
    },
    domain::workflow::CompanyId,
    entities::{
        address::AddressTarget, transport::PrincipalId, workflow_escalation::EscalationPolicy,
    },
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adapters::persistence::blueprint_apply) struct BindingDetails {
    pub desk: String,
    pub kind: u8,
    pub target: String,
    pub trigger: Option<TriggerSpec>,
    pub escalation: Option<EscalationPolicy>,
    pub responder_reviewer: Option<PrincipalId>,
    pub selected: Option<Selection>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adapters::persistence::blueprint_apply) struct Selection {
    pub contract: ChannelReplyContract,
    pub policy: Option<ReplyApprovalPolicy>,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    configuration_revision: i64,
    selected_revision: Option<i64>,
    escalation: Option<Json<EscalationPolicy>>,
    contract: Option<Json<ChannelReplyContract>>,
    approval_policy: Option<Json<ReplyApprovalPolicy>>,
}

pub(super) async fn capture(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    state: &UnitState,
    actor: WorkflowActor,
    production: bool,
    lock: bool,
) -> AppResult<Vec<BindingDetails>> {
    let ids: Vec<_> = state.bindings.iter().map(|binding| binding.id).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query_as::<_, Row>(
        "SELECT binding.id,binding.configuration_revision,settings.binding_revision AS selected_revision,
                NULLIF(config.escalation,'null'::jsonb) AS escalation,settings.contract,settings.approval_policy
         FROM workflow_bindings AS binding
         JOIN workflow_binding_revisions AS config ON (config.company_id,config.binding_id,config.revision)=
             (binding.company_id,binding.id,binding.configuration_revision)
         LEFT JOIN channel_reply_settings AS settings ON (settings.company_id,settings.channel_id,settings.binding_id)=
             (binding.company_id,binding.channel_id,binding.id)
             AND settings.member_principal_id IS NOT DISTINCT FROM binding.member_principal_id
         WHERE binding.company_id=$1 AND binding.id=ANY($2)",
    ).bind(company.as_uuid()).bind(ids).fetch_all(&mut **tx).await?;
    let original_by_local: HashMap<Uuid, Uuid> = if production {
        HashMap::new()
    } else {
        sqlx::query_as::<_, (Uuid, Uuid)>(
            "SELECT principal_id,source_principal_id FROM sandbox_standins WHERE company_id=$1",
        )
        .bind(company.as_uuid())
        .fetch_all(&mut **tx)
        .await?
        .into_iter()
        .collect()
    };
    let rows: HashMap<Uuid, Row> = rows.into_iter().map(|row| (row.id, row)).collect();
    let desks: HashMap<Uuid, String> = state
        .channels
        .iter()
        .map(|desk| (desk.channel.id, desk.channel.slug.to_string()))
        .collect();
    let addresses: HashMap<PrincipalId, String> = state
        .principals
        .iter()
        .filter_map(|row| row.slug.as_ref().map(|slug| (row.id, slug.to_string())))
        .collect();
    let mut details = Vec::new();
    for binding in &state.bindings {
        let Some(row) = rows.get(&binding.id) else {
            continue;
        };
        let Some(desk) = desks.get(&binding.desk) else {
            continue;
        };
        if row
            .selected_revision
            .is_some_and(|revision| revision != row.configuration_revision)
        {
            return Err(super::document::invalid(
                "a selected responder configuration is stale",
            ));
        }
        let (kind, target, responder_reviewer) = match &binding.form {
            LiveBindingForm::Responder { agent, reply, .. } => {
                let Some(agent) = addresses.get(agent) else {
                    continue;
                };
                let reviewer = match reply {
                    crate::application::blueprint::document::ReplySpec::Reviewed => binding
                        .params
                        .get("reviewer")
                        .and_then(Value::as_str)
                        .and_then(|id| Uuid::parse_str(id).ok())
                        .map(|principal| {
                            original_by_local
                                .get(&principal)
                                .copied()
                                .unwrap_or(principal)
                        })
                        .map(PrincipalId::new),
                    crate::application::blueprint::document::ReplySpec::Autonomous => None,
                };
                (0, agent.clone(), reviewer)
            }
            LiveBindingForm::Template { name } => (1, name.clone(), None),
            LiveBindingForm::Procedure => (2, binding.definition.to_string(), None),
            LiveBindingForm::EditedResponder { .. } => continue,
        };
        if production
            && lock
            && let Some(Json(policy)) = &row.approval_policy
        {
            crate::adapters::persistence::workflow::validate_reply_reviewers(
                tx,
                &ConfigureChannelReply {
                    company,
                    target: AddressTarget::Desk(binding.desk),
                    actor,
                    expected: None,
                    responder: None,
                    approval_policy: Some(policy.clone()),
                },
            )
            .await?;
        }
        let selected = if let Some(Json(contract)) = &row.contract {
            let policy = row
                .approval_policy
                .as_ref()
                .map(|Json(policy)| {
                    let reviewers = policy
                        .reviewers()
                        .iter()
                        .map(|reviewer| {
                            if production {
                                Ok(*reviewer)
                            } else {
                                original_by_local.get(reviewer).copied().ok_or_else(|| {
                                    super::document::invalid(
                                        "a final reply reviewer has no source mapping",
                                    )
                                })
                            }
                        })
                        .collect::<AppResult<Vec<_>>>()?;
                    ReplyApprovalPolicy::new(reviewers, policy.timeout().seconds())
                })
                .transpose()?;
            Some(Selection {
                contract: contract.clone(),
                policy,
            })
        } else {
            None
        };
        details.push(BindingDetails {
            desk: desk.clone(),
            kind,
            target,
            trigger: binding.trigger.map(TriggerSpec::from),
            escalation: row.escalation.as_ref().map(|policy| policy.0),
            responder_reviewer,
            selected,
        });
    }
    details.sort_by(|left, right| {
        (&left.desk, left.kind, &left.target).cmp(&(&right.desk, right.kind, &right.target))
    });
    Ok(details)
}

/// The same key the ordinary exporter uses. Remap only procedure identity; names and template
/// selections remain stable while the sandbox's rows are known by fresh identifiers.
pub(super) fn indexed(
    mut details: Vec<BindingDetails>,
    procedures: &BTreeMap<Uuid, Uuid>,
) -> BTreeMap<(String, u8, String), BindingDetails> {
    for detail in &mut details {
        if detail.kind == 2
            && let Ok(original) = Uuid::parse_str(&detail.target)
            && let Some(local) = procedures.get(&original)
        {
            detail.target = local.to_string();
        }
    }
    details
        .into_iter()
        .map(|detail| {
            (
                (detail.desk.clone(), detail.kind, detail.target.clone()),
                detail,
            )
        })
        .collect()
}
