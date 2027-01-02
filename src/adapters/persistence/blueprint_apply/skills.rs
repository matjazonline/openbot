//! Skill steps through the skill owner, and the row locks the apply takes on named skills.
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{Bound, Context, unbound};
use crate::app_error::AppResult;
use crate::application::blueprint::operation::{Change, NewSkill, SkillChanges};
use crate::application::workflow::WorkflowActor;
use crate::domain::workflow::CompanyId;
use crate::entities::creation::CreationProvenance;
use crate::entities::value_objects::SkillSlug;
use crate::use_cases::skill::SkillWrite;

pub(super) async fn create(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &mut Bound,
    skill: &NewSkill,
) -> AppResult<()> {
    let unit = bound.unit(&skill.unit)?;
    let mut write = new_write(skill, context.actor());
    let id = if let Some(setup) = context.setup {
        let assets = setup.attachments.get(skill.slug.as_str());
        write.files = assets.map(|asset| asset.files.clone());
        let history = assets.map_or(&[][..], |asset| asset.historical.as_slice());
        let (created, pins) = crate::adapters::persistence::skill::create_setup_skill_on(
            tx,
            setup.authority,
            context.actor(),
            context.company(),
            unit,
            &write,
            history,
        )
        .await?;
        if !pins.is_empty() {
            bound.setup_skill_history.insert(created.id, pins);
        }
        if assets.is_some_and(|asset| asset.has_files()) {
            super::sandbox_setup::assets::protect(tx, context.company(), "attachment", created.id)
                .await?;
        }
        created.id
    } else {
        crate::adapters::persistence::skill::create_company_skill_on(
            tx,
            context.actor(),
            context.company(),
            unit,
            &write,
        )
        .await?
        .id
    };
    bound.skills.insert(skill.slug.to_string(), id);
    Ok(())
}

/// The live skill with its changed fields, as the whole write the owner replaces it with.
pub(super) async fn update(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    skill: Uuid,
    changes: &SkillChanges,
) -> AppResult<()> {
    let live = context
        .inputs
        .skills
        .iter()
        .find(|candidate| candidate.id == skill)
        .ok_or_else(unbound)?;
    let record = &live.record;
    let pick = |change: &Option<Change<String>>, current: &String| {
        change
            .as_ref()
            .map_or_else(|| current.clone(), |change| change.to.clone())
    };
    let write = SkillWrite {
        access_level: None,
        slug: record.slug.to_string(),
        name: pick(&changes.name, &record.name),
        description: pick(&changes.description, &record.description),
        instructions: pick(&changes.instructions, &record.instructions),
        files: None,
        required_tools: changes
            .required_tools
            .as_ref()
            .map(|change| change.to.clone()),
        created_by: Some(CreationProvenance::user(context.actor().user_id())),
    };
    crate::adapters::persistence::skill::update_company_skill_on(
        tx,
        context.actor(),
        context.company(),
        Some(record.unit),
        skill,
        record.current_revision_id,
        &write,
        None,
        None,
    )
    .await?;
    Ok(())
}

fn new_write(skill: &NewSkill, actor: WorkflowActor) -> SkillWrite {
    SkillWrite {
        access_level: None,
        slug: skill.slug.to_string(),
        name: skill.name.clone(),
        description: skill.description.clone(),
        instructions: skill.instructions.clone(),
        files: None,
        required_tools: Some(skill.required_tools.clone()),
        created_by: Some(CreationProvenance::user(actor.user_id())),
    }
}

/// Hold the document's named skills before the read (gate D1.3 step 4).
pub(super) async fn lock_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    slugs: &[SkillSlug],
) -> AppResult<()> {
    if slugs.is_empty() {
        return Ok(());
    }
    let slugs: Vec<String> = slugs.iter().map(ToString::to_string).collect();
    sqlx::query(
        "SELECT id FROM skills WHERE company_id = $1 AND slug::text = ANY($2) ORDER BY id \
         FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(&slugs)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
