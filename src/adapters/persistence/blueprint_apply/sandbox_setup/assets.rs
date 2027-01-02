//! Bounded setup assets stored with their owning snapshot or sandbox.
use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    adapters::persistence::{
        knowledge::setup::{self as knowledge, SetupKnowledge},
        skill::SetupSkillRevision,
    },
    app_error::{AppError, AppResult},
    application::{
        knowledge::KnowledgeScope, ports::blueprint::UnitState, workflow::WorkflowActor,
    },
    domain::workflow::CompanyId,
    entities::{
        skill_bundle::{SkillFile, validated_skill_file_bytes},
        value_objects::DepartmentSlug,
    },
};

use super::document;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adapters::persistence::blueprint_apply) struct SetupAttachments {
    pub skill: String,
    pub files: Vec<SkillFile>,
    pub historical: Vec<SetupSkillRevision>,
}

impl SetupAttachments {
    pub fn has_files(&self) -> bool {
        !self.files.is_empty() || self.historical.iter().any(|entry| !entry.files.is_empty())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KnowledgeAsset {
    pub unit: DepartmentSlug,
    pub document: SetupKnowledge,
}

pub(super) async fn capture(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    state: &UnitState,
    selected: &[Uuid],
    mut history: BTreeMap<String, Vec<SetupSkillRevision>>,
) -> AppResult<(BTreeMap<String, Vec<u8>>, i16)> {
    let mut assets = BTreeMap::new();
    let ids: Vec<_> = state
        .skills
        .iter()
        .filter(|skill| skill.files > 0)
        .map(|skill| skill.current_revision_id)
        .collect();
    let mut attachments = Vec::new();
    if !ids.is_empty() {
        let rows: Vec<(String, Json<Vec<SkillFile>>)> = sqlx::query_as(
            "SELECT revision.slug::text,revision.files FROM skill_revisions AS revision
             JOIN skills AS skill ON (skill.company_id,skill.id,skill.current_revision_id)=
                                     (revision.company_id,revision.skill_id,revision.id)
             WHERE skill.company_id=$1 AND revision.id=ANY($2) AND revision.access_level=0",
        )
        .bind(company.as_uuid())
        .bind(&ids)
        .fetch_all(&mut **tx)
        .await?;
        if rows.len() != ids.len() {
            return Err(document::invalid(
                "a skill attachment revision is unavailable",
            ));
        }
        attachments.extend(
            rows.into_iter()
                .map(|(skill, Json(files))| SetupAttachments {
                    historical: history.remove(&skill).unwrap_or_default(),
                    skill,
                    files,
                }),
        );
    }
    attachments.extend(
        history
            .into_iter()
            .map(|(skill, historical)| SetupAttachments {
                skill,
                historical,
                files: Vec::new(),
            }),
    );
    if !attachments.is_empty() {
        attachments.sort_by(|left, right| left.skill.cmp(&right.skill));
        validate_attachments(&attachments)?;
        assets.insert("skills".to_owned(), encode(&attachments)?);
    }
    let mut ceiling = 0;
    if !selected.is_empty() {
        if selected.len() > document::MAX_SELECTED_DOCUMENTS {
            return Err(document::bound(
                "selected knowledge documents",
                document::MAX_SELECTED_DOCUMENTS,
            ));
        }
        let units: HashMap<_, _> = state
            .units
            .iter()
            .map(|unit| (unit.department.id.as_uuid(), unit.department.slug.clone()))
            .collect();
        let ids: Vec<_> = units.keys().copied().collect();
        let captured = knowledge::capture(
            tx,
            KnowledgeScope {
                company,
                actor_id: actor.user_id(),
            },
            selected,
            &ids,
        )
        .await?;
        let mut knowledge: Vec<_> = captured
            .into_iter()
            .map(|(unit, doc)| {
                ceiling = ceiling.max(doc.level);
                let unit = units
                    .get(&unit)
                    .cloned()
                    .ok_or_else(|| document::invalid("missing knowledge unit"))?;
                Ok(KnowledgeAsset {
                    unit,
                    document: doc,
                })
            })
            .collect::<AppResult<_>>()?;
        normalize_knowledge(&mut knowledge);
        assets.insert("knowledge".to_owned(), encode(&knowledge)?);
    }
    Ok((assets, ceiling))
}

pub(super) async fn installed_knowledge(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    units: &HashMap<Uuid, DepartmentSlug>,
    ceiling: i16,
) -> AppResult<Option<Vec<u8>>> {
    let ids: Vec<_> = units.keys().copied().collect();
    let selected = knowledge::capture_installed(tx, company, &ids, ceiling).await?;
    if selected.is_empty() {
        return Ok(None);
    }
    let mut documents: Vec<_> = selected
        .into_iter()
        .map(|(unit, doc)| {
            let unit = units
                .get(&unit)
                .cloned()
                .ok_or_else(|| document::invalid("missing copied knowledge unit"))?;
            Ok(KnowledgeAsset {
                unit,
                document: doc,
            })
        })
        .collect::<AppResult<_>>()?;
    normalize_knowledge(&mut documents);
    encode(&documents).map(Some)
}

fn normalize_knowledge(documents: &mut [KnowledgeAsset]) {
    documents.sort_by(|left, right| {
        (&left.unit, &left.document.name, left.document.level).cmp(&(
            &right.unit,
            &right.document.name,
            right.document.level,
        ))
    });
}

pub(in crate::adapters::persistence::blueprint_apply) async fn protect(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    kind: &str,
    id: Uuid,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO sandbox_setup_protections(company_id,kind,object_id) VALUES ($1,$2,$3)",
    )
    .bind(company.as_uuid())
    .bind(kind)
    .bind(id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(super) fn validate_attachments(attachments: &[SetupAttachments]) -> AppResult<()> {
    let mut bytes = 0usize;
    for entry in attachments {
        for files in std::iter::once(&entry.files)
            .chain(entry.historical.iter().map(|revision| &revision.files))
        {
            let length = validated_skill_file_bytes(files).map_err(AppError::BadRequest)?;
            bytes = bytes
                .checked_add(length)
                .filter(|bytes| *bytes <= document::MAX_ATTACHMENT_BYTES)
                .ok_or_else(|| {
                    document::bound(
                        "decoded skill attachment bytes",
                        document::MAX_ATTACHMENT_BYTES,
                    )
                })?;
        }
    }
    Ok(())
}

fn encode(value: &impl Serialize) -> AppResult<Vec<u8>> {
    let value =
        serde_json::to_value(value).map_err(|_| document::invalid("invalid setup asset"))?;
    serde_json::to_vec(&value).map_err(|_| document::invalid("invalid setup asset"))
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(bytes: Option<&Vec<u8>>) -> AppResult<Vec<T>> {
    bytes
        .map(|value| {
            serde_json::from_slice(value).map_err(|_| document::invalid("invalid setup asset"))
        })
        .transpose()
        .map(Option::unwrap_or_default)
}
