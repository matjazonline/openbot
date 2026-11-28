use super::*;
use crate::domain::entities::{
    channel::ChannelAccessMode,
    creation::CreationProvenance,
    participant::{ChannelPrincipalGrant, GrantProvenance, PrincipalCapability},
    thread::ThreadParticipantProjection,
    transport::PrincipalId,
    value_objects::ChannelSlug,
};

fn channel(company_id: CompanyId, mode: ChannelAccessMode) -> Channel {
    Channel {
        unit_archived: false,
        kind: Default::default(),
        id: Uuid::new_v4(),
        company_id: company_id.as_uuid(),
        name: "Related".into(),
        description: None,
        slug: ChannelSlug::from("related"),
        alias_slugs: vec![],
        participant_emails: None,
        access_mode: mode,
        principal_grants: vec![],
        enabled: true,
        add_3rd_party: false,
        created_by: CreationProvenance::system(),
        created_at: chrono::Utc::now(),
        settings_revision: 0,
        department_id: crate::entities::department::DepartmentId::random(),
    }
}

fn thread(channel: &Channel) -> Thread {
    Thread {
        id: Uuid::new_v4(),
        company_id: channel.company_id,
        target: crate::entities::address::AddressTarget::Desk(channel.id),
        subject: "Related".into(),
        participant_principal_ids: vec![],
        participant_projection: ThreadParticipantProjection::default(),
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    }
}

fn related(channel: &Channel) -> RelatedAssociation {
    RelatedAssociation::Channel(RelatedChannelId::new(channel.id))
}

fn admitted_request(
    company_id: CompanyId,
    version_id: VersionId,
    key: &str,
    association: RelatedAssociation,
) -> AdmitWorkflowRequest {
    let mut request = request(company_id, version_id, key, json!(1));
    request.association = association;
    request
}

fn set_membership(
    store: &MemoryStore,
    company_id: CompanyId,
    membership: CompanyMembership,
    principal_id: Option<PrincipalId>,
) {
    store.state.lock().unwrap().access.insert(
        (company_id, actor().user_id()),
        PrincipalAccessContext {
            access_level: crate::entities::access_level::fixture_level(membership),
            principal_id,
            membership,
            grant_authority: crate::entities::participant::PrincipalGrantAuthority::Available,
        },
    );
}

mod association;
mod cancellation;
mod membership;
mod reader_errors;
mod replay;
mod resources;
mod visibility;
