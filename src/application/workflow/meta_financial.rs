//! Reviewed audience for restricted native Marketing and Shop decisions.

use crate::app_error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

const MAX_READERS: usize = 8;

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub id: Uuid,
    pub member: Uuid,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NativeAuthority {
    pub peer: Uuid,
    pub company: Uuid,
    pub unit: Uuid,
    pub store: Uuid,
    pub shop: Uuid,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NativeCredential {
    pub id: Uuid,
    pub generation: i64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Audience {
    pub actor: Enrollment,
    pub readers: Vec<Enrollment>,
    pub shop_credential: Uuid,
    pub profit_credential: Option<NativeCredential>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub installation: Uuid,
    pub connection: Uuid,
    pub native: NativeAuthority,
    pub site: Uuid,
    pub sources: Sources,
    pub audience: Audience,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourcePin {
    pub connection: Uuid,
    pub revision: i64,
    pub credential_revision: i64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sources {
    pub shop: SourcePin,
    pub marketing: SourcePin,
    pub profit: Option<SourcePin>,
}

#[derive(Clone)]
pub struct OutboundAudience {
    pub native: NativeAuthority,
    pub site: Uuid,
    pub check: CheckAudience,
    pub token: secrecy::SecretString,
}

impl SourcePin {
    pub(crate) fn matches(self, id: Uuid, revision: i64, credential: i64) -> bool {
        (self.connection, self.revision, self.credential_revision) == (id, revision, credential)
    }
}

impl Sources {
    pub(crate) fn for_tool(&self, tool: &str) -> Option<(SourcePin, &'static str)> {
        let marketing = |pin| Some((pin, "/mcp/marketing"));
        match tool {
            "get_shop" | "rank_products" | "confirm_ranked_product" => {
                Some((self.shop, "/mcp/shop"))
            }
            "rank_idea_profit" => self.profit.and_then(marketing),
            "get_account_status"
            | "get_performance"
            | "list_ideas"
            | "get_idea"
            | "get_variant"
            | "list_ready_variants"
            | "create_idea"
            | "reserve_variant_plan"
            | "create_variant"
            | "get_lineage_receipt"
            | "list_meta_objects"
            | "get_proposal"
            | "get_publication_scope"
            | "get_publication_attempt"
            | "propose_publish_variant" => marketing(self.marketing),
            _ => None,
        }
    }
}
#[derive(Clone, Serialize)]
pub struct CheckAudience {
    pub installation: Uuid,
    pub company: Uuid,
    pub audience: Audience,
    pub viewer: Option<Enrollment>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentInvite {
    pub connection: Uuid,
    pub installation: Uuid,
    pub enrollment: Uuid,
    pub claim: secrecy::SecretString,
}

#[derive(Serialize)]
pub struct ClaimEnrollment<'a> {
    pub installation: Uuid,
    pub company: Uuid,
    pub enrollment: Uuid,
    pub member: Uuid,
    pub claim: &'a str,
}

pub(crate) fn denied() -> AppError {
    AppError::Forbidden("Restricted Meta workflow authority is unavailable".into())
}

pub(crate) const SCOPE_PARAMETER: &str = "meta_financial_scope";

pub(super) fn admission_delivery(
    params: &serde_json::Value,
    request: &super::AdmitWorkflowRequest,
) -> AppResult<super::DeliveryPolicy> {
    if params.get(SCOPE_PARAMETER).is_none() {
        return Ok(request.delivery_policy);
    }
    use crate::domain::workflow::TriggerSource;
    if request.history_session.is_some()
        || !matches!(
            request.trigger.source(),
            TriggerSource::Manual | TriggerSource::Schedule { .. }
        )
    {
        return Err(denied());
    }
    Ok(super::DeliveryPolicy::InAppOnly)
}

impl Scope {
    pub(crate) fn request(
        &self,
        company: Uuid,
        actor: Uuid,
        viewer: Option<Uuid>,
    ) -> AppResult<CheckAudience> {
        if !self.valid() {
            return Err(denied());
        }
        let viewer = viewer
            .map(|member| {
                self.audience
                    .readers
                    .iter()
                    .copied()
                    .find(|reader| reader.member == member)
                    .ok_or_else(denied)
            })
            .transpose()?;
        let mut audience = self.audience.clone();
        audience.actor = audience
            .readers
            .iter()
            .copied()
            .find(|member| member.member == actor)
            .ok_or_else(denied)?;
        Ok(CheckAudience {
            installation: self.installation,
            company,
            audience,
            viewer,
        })
    }

    fn valid(&self) -> bool {
        let mut members = HashSet::new();
        let mut enrollments = HashSet::new();
        [
            self.installation,
            self.connection,
            self.native.peer,
            self.native.company,
            self.native.unit,
            self.native.store,
            self.native.shop,
            self.audience.shop_credential,
            self.site,
        ]
        .into_iter()
        .all(|id| !id.is_nil())
            && self.sources.profit.is_some() == self.audience.profit_credential.is_some()
            && [
                Some(self.sources.shop),
                Some(self.sources.marketing),
                self.sources.profit,
            ]
            .into_iter()
            .flatten()
            .all(|pin| {
                pin.revision > 0
                    && pin.credential_revision > 0
                    && !pin.connection.is_nil()
                    && pin.connection != self.connection
            })
            && self.sources.shop.connection != self.sources.marketing.connection
            && self.sources.profit.is_none_or(|pin| {
                pin.connection != self.sources.shop.connection
                    && pin.connection != self.sources.marketing.connection
            })
            && (1..=MAX_READERS).contains(&self.audience.readers.len())
            && self.audience.readers.contains(&self.audience.actor)
            && self
                .audience
                .profit_credential
                .as_ref()
                .is_none_or(|value| !value.id.is_nil() && value.generation > 0)
            && self.audience.readers.iter().all(|reader| {
                !reader.id.is_nil()
                    && !reader.member.is_nil()
                    && members.insert(reader.member)
                    && enrollments.insert(reader.id)
            })
    }
}
