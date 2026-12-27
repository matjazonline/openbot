use super::*;
use crate::entities::{
    company::Company, company_member::CompanyMembership, value_objects::EmailAddress,
};
use crate::use_cases::company_test_support::MockCompanyPersistence;
use chrono::Utc;

use std::sync::Mutex;

/// The company double every agent test uses: the given companies (each with its owner's row),
/// these memberships, and one OpenAI connection with a key -- agent creation validates models
/// against it.
fn company_double(
    companies: Vec<Company>,
    members: Vec<(Uuid, Uuid, CompanyMembership)>,
) -> MockCompanyPersistence {
    MockCompanyPersistence::new(companies)
        .with_memberships(members)
        .with_model_connections(
            vec![crate::entities::company::CompanyModelConnection {
                id: uuid::Uuid::nil(),
                unit_id: uuid::Uuid::nil(),
                unit_name: "Root".into(),
                in_root: true,
                provider: "openai".into(),
                models: vec!["gpt-4o".into()],
                is_default: true,
                has_api_key: true,
            }],
            Some("test-key"),
        )
}

struct MockAgentPersistence {
    agents: Mutex<Vec<Agent>>,
}

#[async_trait]
impl AgentPersistence for MockAgentPersistence {
    async fn list_managed_agents(
        &self,
        _actor: WorkflowActor,
        company: CompanyId,
    ) -> AppResult<Vec<Agent>> {
        self.list_by_company_id(company.as_uuid()).await
    }

    async fn update_library_agent(&self, id: Uuid, write: AgentWrite) -> AppResult<Agent> {
        if self
            .get_by_id(id)
            .await?
            .is_none_or(|agent| agent.company_id.is_some())
        {
            return Err(agent_not_found());
        }
        self.update(id, write).await
    }

    async fn delete_library_agent(&self, id: Uuid) -> AppResult<()> {
        if self
            .get_by_id(id)
            .await?
            .is_none_or(|agent| agent.company_id.is_some())
        {
            return Err(agent_not_found());
        }
        self.delete(id).await
    }

    async fn create(&self, company_id: Uuid, write: AgentWrite) -> AppResult<Agent> {
        let agent = Agent {
            open_to_public: write.open_to_public,
            native_permissions: write.native_permissions,
            draft_revision: crate::entities::agent_capability::AgentDraftRevision::new(1).unwrap(),
            id: Uuid::new_v4(),
            company_id: Some(company_id),
            name: write.name,
            slug: write.slug,
            provider: write.provider,
            model: write.model,
            system_prompt: write.system_prompt,
            description: write.description,
            avatar_url: write.avatar_url,
            created_by: crate::entities::creation::CreationProvenance::system(),
            created_at: Utc::now(),
        };
        self.agents.lock().unwrap().push(agent.clone());
        Ok(agent)
    }

    async fn create_library(&self, write: AgentWrite) -> AppResult<Agent> {
        let mut agent = AgentPersistence::create(self, Uuid::nil(), write).await?;
        agent.company_id = None;
        if let Some(stored) = self
            .agents
            .lock()
            .unwrap()
            .iter_mut()
            .find(|stored| stored.id == agent.id)
        {
            stored.company_id = None;
        }
        Ok(agent)
    }

    async fn get_by_id(&self, id: Uuid) -> AppResult<Option<Agent>> {
        Ok(self
            .agents
            .lock()
            .unwrap()
            .iter()
            .find(|a| a.id == id)
            .cloned())
    }

    async fn list_by_company_id(&self, company_id: Uuid) -> AppResult<Vec<Agent>> {
        Ok(self
            .agents
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.company_id == Some(company_id))
            .cloned()
            .collect())
    }

    async fn list_library(&self) -> AppResult<Vec<Agent>> {
        Ok(self
            .agents
            .lock()
            .unwrap()
            .iter()
            .filter(|agent| agent.company_id.is_none())
            .cloned()
            .collect())
    }

    async fn update(&self, id: Uuid, write: AgentWrite) -> AppResult<Agent> {
        let mut list = self.agents.lock().unwrap();
        let agent = list
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| AppError::Internal("Not found".into()))?;

        agent.name = write.name;
        agent.slug = write.slug;
        agent.open_to_public = write.open_to_public;
        agent.provider = write.provider;
        agent.model = write.model;
        agent.system_prompt = write.system_prompt;
        agent.native_permissions = write.native_permissions;
        agent.description = write.description;
        agent.avatar_url = write.avatar_url;
        Ok(agent.clone())
    }

    async fn delete(&self, id: Uuid) -> AppResult<()> {
        self.agents.lock().unwrap().retain(|a| a.id != id);
        Ok(())
    }
}

/// Company-agent creation over the mock: the agent row and a desk id; the desk itself and the
/// model pinning are persistence's, tested there.
#[async_trait]
impl CompanyAgents for MockAgentPersistence {
    async fn create(
        &self,
        _actor: WorkflowActor,
        company: CompanyId,
        write: AgentWrite,
        _placement: Option<AgentPlacement>,
    ) -> AppResult<CreatedAgent> {
        if self
            .agents
            .lock()
            .unwrap()
            .iter()
            .any(|agent| agent.company_id == Some(company.as_uuid()) && agent.slug == write.slug)
        {
            return Err(AppError::Conflict(
                "An agent with that slug already exists.".into(),
            ));
        }
        Ok(CreatedAgent {
            agent: AgentPersistence::create(self, company.as_uuid(), write).await?,
            principal_id: crate::entities::transport::PrincipalId::random(),
        })
    }

    async fn copy_from_library(
        &self,
        actor: WorkflowActor,
        company: CompanyId,
        _library_agent_id: Uuid,
        write: AgentWrite,
        placement: Option<AgentPlacement>,
    ) -> AppResult<CreatedAgent> {
        CompanyAgents::create(self, actor, company, write, placement).await
    }
}

#[async_trait]
impl crate::application::agent::AgentDraftPersistence for MockAgentPersistence {
    async fn delete_company_agent(
        &self,
        scope: crate::application::agent::AgentPublicationScope,
    ) -> AppResult<()> {
        if self
            .get_by_id(scope.agent.as_uuid())
            .await?
            .is_none_or(|agent| agent.company_id != Some(scope.company.as_uuid()))
        {
            return Err(agent_not_found());
        }
        self.delete(scope.agent.as_uuid()).await
    }

    async fn save_company_agent(
        &self,
        request: crate::application::agent::SaveCompanyAgent,
    ) -> AppResult<Agent> {
        if request.tools.is_some() {
            return Err(AppError::BadRequest(
                "This metadata fixture does not implement tool assignment".into(),
            ));
        }
        let mut list = self.agents.lock().unwrap();
        let agent = list
            .iter_mut()
            .find(|agent| {
                agent.id == request.scope.agent.as_uuid()
                    && agent.company_id == Some(request.scope.company.as_uuid())
            })
            .ok_or_else(agent_not_found)?;
        if agent.draft_revision != request.expected_revision {
            return Err(AppError::Conflict("Agent draft changed".into()));
        }
        agent.name = request.write.name;
        agent.slug = request.write.slug;
        agent.provider = request.write.provider;
        agent.model = request.write.model;
        agent.system_prompt = request.write.system_prompt;
        agent.description = request.write.description;
        agent.avatar_url = request.write.avatar_url;
        agent.draft_revision = crate::entities::agent_capability::AgentDraftRevision::new(
            agent.draft_revision.get() + 1,
        )
        .unwrap();
        Ok(agent.clone())
    }
}

/// A company, its owner, and the use cases over mock persistence.
struct Fixture {
    owner_id: Uuid,
    company_id: Uuid,
    use_cases: AgentUseCases,
}

fn fixture() -> Fixture {
    let owner_id = Uuid::new_v4();
    let company_id = Uuid::new_v4();
    let company_persistence = Arc::new(company_double(
        vec![Company {
            kind: crate::entities::company::CompanyKind::Production,
            source_company_id: None,
            sandbox_display: None,
            allow_agent_procedures: false,
            channel_defaults: Default::default(),
            id: company_id,
            user_id: owner_id,
            name: "Acme Corp".to_string(),
            slug: "acme".into(),
            avatar_url: None,
            created_at: Utc::now(),
        }],
        Vec::new(),
    ));
    let agent_persistence = Arc::new(MockAgentPersistence {
        agents: Mutex::new(Vec::new()),
    });

    Fixture {
        owner_id,
        company_id,
        use_cases: AgentUseCases::new(
            company_persistence,
            agent_persistence.clone(),
            agent_persistence.clone(),
            crate::use_cases::agent::SpamScanning::Unavailable,
        )
        .with_company_agents(agent_persistence),
    }
}

fn support_agent() -> AgentWrite {
    AgentWrite {
        name: "Support Triage".into(),
        slug: "support-triage".into(),
        ..Default::default()
    }
}

/// 01DEP-P03-D2: creation goes through company-agent creation, which answers with the agent's
/// default desk; without it configured, creation refuses rather than writing a bare agent.
#[tokio::test]
async fn agent_direct_address_creation_goes_through_company_agents() {
    let fixture = fixture();
    let created = fixture
        .use_cases
        .create_agent(fixture.owner_id, fixture.company_id, support_agent(), None)
        .await
        .expect("the agent is created");
    assert_eq!(created.agent.slug, "support-triage");
    assert_eq!(created.agent.company_id, Some(fixture.company_id));
    assert!(!created.principal_id.as_uuid().is_nil());

    let unconfigured = AgentUseCases::new(
        Arc::new(company_double(Vec::new(), Vec::new())),
        Arc::new(MockAgentPersistence {
            agents: Mutex::new(Vec::new()),
        }),
        Arc::new(MockAgentPersistence {
            agents: Mutex::new(Vec::new()),
        }),
        crate::use_cases::agent::SpamScanning::Unavailable,
    );
    assert!(matches!(
        unconfigured.company_agents(),
        Err(AppError::Internal(message)) if message == "agent creation is not configured"
    ));
}

/// The Simple tab checks the agent before it expands the prompt, so the two must refuse the same
/// things.
#[tokio::test]
async fn validating_a_new_agent_normalizes_the_handle_and_refuses_an_unavailable_model() {
    let fixture = fixture();

    let validated = fixture
        .use_cases
        .validate_new_agent(
            fixture.owner_id,
            fixture.company_id,
            AgentWrite {
                name: "  Support Triage  ".into(),
                slug: "Support Triage".into(),
                ..Default::default()
            },
        )
        .await
        .expect("a plain agent validates");
    assert_eq!(validated.name, "Support Triage");
    assert_eq!(validated.slug, "support-triage");

    let refused = fixture
        .use_cases
        .validate_new_agent(
            fixture.owner_id,
            fixture.company_id,
            AgentWrite {
                provider: Some("anthropic".into()),
                model: Some("claude-not-enabled".into()),
                ..support_agent()
            },
        )
        .await;
    assert!(
        matches!(refused, Err(AppError::BadRequest(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn company_owner_agent_crud_flow_works() {
    let owner_id = Uuid::new_v4();
    let company_id = Uuid::new_v4();

    let company_persistence = Arc::new(company_double(
        vec![Company {
            kind: crate::entities::company::CompanyKind::Production,
            source_company_id: None,
            sandbox_display: None,
            allow_agent_procedures: false,
            channel_defaults: Default::default(),
            id: company_id,
            user_id: owner_id,
            name: "Acme Corp".to_string(),
            slug: "acme".into(),
            avatar_url: None,
            created_at: Utc::now(),
        }],
        Vec::new(),
    ));

    let agent_persistence = Arc::new(MockAgentPersistence {
        agents: Mutex::new(Vec::new()),
    });

    let use_cases = AgentUseCases::new(
        company_persistence,
        agent_persistence.clone(),
        agent_persistence.clone(),
        crate::use_cases::agent::SpamScanning::Unavailable,
    )
    .with_company_agents(agent_persistence);

    // 0. Invalid reserved suffix slug rejection test
    let invalid_res = use_cases
        .create_agent(
            owner_id,
            company_id,
            AgentWrite {
                name: "Quiet Bot".to_string(),
                slug: "quiet".to_string(),
                ..Default::default()
            },
            None,
        )
        .await
        .map(|created| created.agent);
    assert!(invalid_res.is_err());

    // 1. Owner creates agent

    let agent = use_cases
        .create_agent(
            owner_id,
            company_id,
            AgentWrite {
                name: "Support Bot".to_string(),
                slug: "support-bot".to_string(),
                provider: Some("openai".to_string()),
                model: Some("gpt-4o".to_string()),
                system_prompt: Some("Prompt".to_string()),
                ..Default::default()
            },
            None,
        )
        .await
        .map(|created| created.agent)
        .unwrap();

    assert_eq!(agent.name, "Support Bot");
    assert_eq!(agent.slug, "support-bot");
    assert_eq!(agent.provider.as_deref(), Some("openai"));
    assert_eq!(agent.model.as_deref(), Some("gpt-4o"));
    assert_eq!(agent.system_prompt.as_deref(), Some("Prompt"));

    // 2. Non-owner cannot create agent
    let non_owner_id = Uuid::new_v4();
    let err = use_cases
        .create_agent(
            non_owner_id,
            company_id,
            AgentWrite {
                name: "Hacker Bot".to_string(),
                slug: "hacker-bot".to_string(),
                ..Default::default()
            },
            None,
        )
        .await
        .map(|created| created.agent);
    assert!(err.is_err());

    // 3. List agents for company
    let list = use_cases
        .list_company_agents(owner_id, company_id)
        .await
        .unwrap();
    assert_eq!(list.len(), 1);

    // 4. Update agent
    let invalid_model = use_cases
        .update_agent(
            owner_id,
            company_id,
            crate::application::agent::CompanyAgentUpdate {
                agent: crate::entities::agent_capability::AgentId::new(agent.id),
                expected_revision: agent.draft_revision,
                write: AgentWrite {
                    name: "Updated Bot".to_string(),
                    slug: "updated-bot".to_string(),
                    provider: Some("anthropic".to_string()),
                    model: Some("claude-3-5-sonnet".to_string()),
                    ..Default::default()
                },
                tools: None,
            },
        )
        .await;
    assert!(invalid_model.is_err());

    let updated = use_cases
        .update_agent(
            owner_id,
            company_id,
            crate::application::agent::CompanyAgentUpdate {
                agent: crate::entities::agent_capability::AgentId::new(agent.id),
                expected_revision: agent.draft_revision,
                write: AgentWrite {
                    name: "Updated Bot".to_string(),
                    slug: "updated-bot".to_string(),
                    provider: Some("openai".to_string()),
                    model: Some("gpt-4o".to_string()),
                    ..Default::default()
                },
                tools: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.name, "Updated Bot");
    assert_eq!(updated.slug, "updated-bot");
    assert_eq!(updated.provider.as_deref(), Some("openai"));
    assert_eq!(updated.model.as_deref(), Some("gpt-4o"));
    assert_eq!(updated.system_prompt, None);

    // 5. Delete agent
    use_cases
        .delete_agent(owner_id, company_id, agent.id)
        .await
        .unwrap();

    let list_after = use_cases
        .list_company_agents(owner_id, company_id)
        .await
        .unwrap();
    assert_eq!(list_after.len(), 0);
}

#[test]
fn prompt_generation_requires_explicitly_owned_credentials() {
    let company_error = PromptGeneratorLlm::resolve_explicit(
        &ModelProvider::canonical("google"),
        &ModelName::canonical("gemini-2.5-flash"),
        None,
    )
    .err()
    .expect("a company without its own key must be rejected");
    assert!(company_error.to_string().contains("API key is missing"));

    let global_provider_error = PromptGeneratorLlm::resolve_global(None, None, Some("key"))
        .err()
        .expect("a global prompt must name its provider");
    assert!(
        global_provider_error
            .to_string()
            .contains("provider is required")
    );

    let global_key_error = PromptGeneratorLlm::resolve_global(Some("openai"), None, None)
        .err()
        .expect("a global prompt must supply its own key");
    assert!(global_key_error.to_string().contains("API key is required"));
}

/// Members may read agents used by their inbox, while only owners and admins may configure
/// them. Both paths must still stop at the company's edge.
#[tokio::test]
async fn members_read_agents_and_admins_manage_them() {
    let owner_id = Uuid::new_v4();
    let admin_id = Uuid::new_v4();
    let member_id = Uuid::new_v4();
    let stranger_id = Uuid::new_v4();
    let company_id = Uuid::new_v4();
    let other_company_id = Uuid::new_v4();

    let company = |id: Uuid, user_id: Uuid, slug: &str| Company {
        kind: crate::entities::company::CompanyKind::Production,
        source_company_id: None,
        sandbox_display: None,
        allow_agent_procedures: false,
        channel_defaults: Default::default(),
        id,
        user_id,
        name: "Acme Corp".to_string(),
        slug: slug.into(),
        avatar_url: None,
        created_at: Utc::now(),
    };

    let company_persistence = Arc::new(company_double(
        vec![
            company(company_id, owner_id, "acme"),
            company(other_company_id, Uuid::new_v4(), "other"),
        ],
        vec![
            (admin_id, company_id, CompanyMembership::Admin),
            (member_id, company_id, CompanyMembership::Member),
        ],
    ));
    let agent_persistence = Arc::new(MockAgentPersistence {
        agents: Mutex::new(Vec::new()),
    });
    let use_cases = AgentUseCases::new(
        company_persistence,
        agent_persistence.clone(),
        agent_persistence.clone(),
        crate::use_cases::agent::SpamScanning::Unavailable,
    )
    .with_company_agents(agent_persistence);

    let agent = use_cases
        .create_agent(
            owner_id,
            company_id,
            AgentWrite {
                name: "Support Bot".to_string(),
                slug: "support-bot".to_string(),
                ..Default::default()
            },
            None,
        )
        .await
        .map(|created| created.agent)
        .expect("the owner creates the agent");

    let viewer = |user_id: Uuid, email: &str| Viewer {
        user_id,
        email: EmailAddress::from(email),
        email_verified_at: Some(chrono::Utc::now()),
    };

    // The member reads it, exactly as the owner does.
    assert_eq!(
        use_cases
            .get_readable_agent(
                &viewer(member_id, "member@example.com"),
                company_id,
                agent.id
            )
            .await
            .expect("a lookup")
            .map(|found| found.id),
        Some(agent.id)
    );
    assert_eq!(
        use_cases
            .get_readable_agent(&viewer(owner_id, "owner@example.com"), company_id, agent.id)
            .await
            .expect("a lookup")
            .map(|found| found.id),
        Some(agent.id)
    );

    // A stranger to the company does not.
    assert!(
        use_cases
            .get_readable_agent(
                &viewer(stranger_id, "stranger@example.com"),
                company_id,
                agent.id
            )
            .await
            .expect("a lookup")
            .is_none()
    );

    // Nor does the member reach it through a company they are nothing to.
    assert!(
        use_cases
            .get_readable_agent(
                &viewer(member_id, "member@example.com"),
                other_company_id,
                agent.id
            )
            .await
            .expect("a lookup")
            .is_none()
    );

    // Reading is all an ordinary membership grants.
    assert!(
        use_cases
            .list_company_agents(member_id, company_id)
            .await
            .is_err()
    );

    // An admin can list, create, update and delete company agents.
    assert_eq!(
        use_cases
            .list_company_agents(admin_id, company_id)
            .await
            .expect("an admin lists agents")
            .len(),
        1
    );
    let managed = use_cases
        .create_agent(
            admin_id,
            company_id,
            AgentWrite {
                name: "Admin Bot".into(),
                slug: "admin-bot".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .map(|created| created.agent)
        .expect("an admin creates an agent");
    let managed = use_cases
        .update_agent(
            admin_id,
            company_id,
            crate::application::agent::CompanyAgentUpdate {
                agent: crate::entities::agent_capability::AgentId::new(managed.id),
                expected_revision: managed.draft_revision,
                write: AgentWrite {
                    name: "Managed Bot".into(),
                    slug: "managed-bot".into(),
                    ..Default::default()
                },
                tools: None,
            },
        )
        .await
        .expect("an admin updates an agent");
    assert_eq!(managed.name, "Managed Bot");
    use_cases
        .delete_agent(admin_id, company_id, managed.id)
        .await
        .expect("an admin deletes an agent");
}

#[tokio::test]
async fn a_library_pick_is_copied_into_the_company_with_a_model_it_can_run() {
    let owner_id = Uuid::new_v4();
    let company_id = Uuid::new_v4();
    let company_persistence = Arc::new(company_double(
        vec![Company {
            kind: crate::entities::company::CompanyKind::Production,
            source_company_id: None,
            sandbox_display: None,
            allow_agent_procedures: false,
            channel_defaults: Default::default(),
            id: company_id,
            user_id: owner_id,
            name: "Acme Corp".to_string(),
            slug: "acme".into(),
            avatar_url: None,
            created_at: Utc::now(),
        }],
        Vec::new(),
    ));

    // A library definition is one with no company of its own.
    let definition = |name: &str, slug: &str, provider: &str, model: &str| Agent {
        open_to_public: false,
        native_permissions: Default::default(),
        draft_revision: crate::entities::agent_capability::AgentDraftRevision::new(1).unwrap(),
        id: Uuid::new_v4(),
        company_id: None,
        name: name.to_string(),
        slug: slug.to_string(),
        provider: Some(provider.to_string()),
        model: Some(model.to_string()),
        system_prompt: Some("Answer briefly.".into()),
        description: Some("Sorts support mail".into()),
        avatar_url: None,
        created_by: CreationProvenance::system(),
        created_at: Utc::now(),
    };
    let runnable = definition("Triage", "triage", "openai", "gpt-4o");
    let elsewhere = definition(
        "Billing",
        "billing",
        "anthropic",
        "claude-3-5-sonnet-20241022",
    );
    let agent_persistence = Arc::new(MockAgentPersistence {
        agents: Mutex::new(vec![runnable.clone(), elsewhere.clone()]),
    });
    let use_cases = AgentUseCases::new(
        company_persistence,
        agent_persistence.clone(),
        agent_persistence.clone(),
        crate::use_cases::agent::SpamScanning::Unavailable,
    )
    .with_company_agents(agent_persistence.clone());

    // The definition is copied field for field, and the company owns the copy.
    let provisioned = use_cases
        .create_agent_from_library(owner_id, company_id, runnable.id, None)
        .await
        .expect("the owner picks a library agent");
    assert_eq!(provisioned.agent.company_id, Some(company_id));
    assert_ne!(provisioned.agent.id, runnable.id);
    assert_eq!(provisioned.agent.name, "Triage");
    assert_eq!(provisioned.agent.slug, "triage");
    assert_eq!(provisioned.agent.provider.as_deref(), Some("openai"));
    assert_eq!(provisioned.agent.model.as_deref(), Some("gpt-4o"));
    assert_eq!(
        provisioned.agent.system_prompt.as_deref(),
        Some("Answer briefly.")
    );
    assert!(provisioned.warnings.is_empty());

    // A definition published on a model this company has not enabled still gets created, with
    // its own model dropped and a warning saying why. Its desk answers on an explicit model
    // (01DEP-P03-D3), so persistence pins its department's default inside the creating
    // transaction (Plan07 02A.2); this double creates the write as handed over, unpinned.
    let pinned = use_cases
        .create_agent_from_library(owner_id, company_id, elsewhere.id, None)
        .await
        .expect("a pick whose model is unavailable here");
    assert_eq!(pinned.agent.provider, None);
    assert_eq!(pinned.agent.model, None);
    assert_eq!(
        pinned
            .warnings
            .iter()
            .map(|warning| warning.code.as_str())
            .collect::<Vec<_>>(),
        vec!["library_model_unavailable"]
    );
    // A copy published on a model the company runs keeps it; a definition with none is pinned
    // and says so.
    let mut unmodelled = definition("Notes", "notes", "openai", "gpt-4o");
    unmodelled.provider = None;
    unmodelled.model = None;
    agent_persistence
        .agents
        .lock()
        .unwrap()
        .push(unmodelled.clone());
    let defaulted = use_cases
        .create_agent_from_library(owner_id, company_id, unmodelled.id, None)
        .await
        .expect("a pick with no model of its own");
    // Persistence pins it inside the creating transaction (Plan07 02A.2) and the use case then
    // warns `library_model_pinned`; this double creates the write unpinned, so neither happens.
    assert_eq!(defaulted.agent.provider, None);
    assert_eq!(defaulted.agent.model, None);
    assert!(defaulted.warnings.is_empty());

    // A company agent is not a library definition, so it cannot be picked as one.
    assert!(
        use_cases
            .create_agent_from_library(owner_id, company_id, provisioned.agent.id, None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn nonoperators_cannot_manage_library_agents_or_spend_prompt_credentials() {
    let f = fixture();
    let caller = Caller::user(f.owner_id);
    assert!(matches!(
        f.use_cases
            .create_library_agent(&caller, support_agent())
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(f.use_cases.list_library_agents().await.unwrap().is_empty());
    let definition = f
        .use_cases
        .create_library_agent(&Caller::operator(f.owner_id), support_agent())
        .await
        .unwrap();
    assert!(matches!(
        f.use_cases.library_agents_for(&caller).await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases.library_agent_for(&caller, definition.id).await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .update_library_agent(&caller, definition.id, support_agent())
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .delete_library_agent(&caller, definition.id)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .generate_library_system_prompt(&caller, "do work", None, None, None)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert_eq!(
        f.use_cases.get_library_agent(definition.id).await.unwrap(),
        Some(definition)
    );
}
