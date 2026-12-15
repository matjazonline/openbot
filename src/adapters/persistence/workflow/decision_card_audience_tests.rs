//! fix-review D2.1: an approval card goes only to a conversation whose readers review the
//! decision: a bound private or standard channel, or a direct message with a reviewer. Never a
//! WhatsApp number or a public or shared channel.
use super::*;
use crate::adapters::persistence::test_support::{
    company_person, insert_company_with_owner, test_pool,
};
use crate::entities::company_member::CompanyAccessRole;
use crate::entities::transport::ExternalConversationKind as Kind;

async fn authored_by(persistence: &PostgresPersistence, company: Uuid, author: Uuid) -> Uuid {
    let message = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO messages (id, company_id, author_principal_id, subject, clean_text_body, \
           direction, role, content_exact, correlation_id, content_hash, audience) \
         VALUES ($1, $2, $3, 'Inquiry', 'please approve', 'inbound', 'human', NULL, $4, $5, \
           'external_conversation')",
    )
    .bind(message)
    .bind(company)
    .bind(author)
    .bind(Uuid::new_v4())
    .bind(vec![0x42_u8; 32])
    .execute(persistence.pool())
    .await
    .unwrap();
    message
}

#[tokio::test]
async fn decision_card_audience_is_the_reviewers_conversation_only() {
    let Some(pool) = test_pool().await else {
        return;
    };
    let persistence = PostgresPersistence::new(pool.clone());
    let owner = Uuid::new_v4();
    sqlx::query("INSERT INTO users(id,username,email,password_hash) VALUES($1,$2,$3,'test')")
        .bind(owner)
        .bind(owner.simple().to_string())
        .bind(format!("{}@example.test", owner.simple()))
        .execute(&pool)
        .await
        .unwrap();
    let company = Uuid::new_v4();
    insert_company_with_owner(
        &pool,
        company,
        "Card audience",
        &format!("card-audience-{}", company.simple()),
        owner,
    )
    .await;
    let (_, reviewer) = company_person(&persistence, company, CompanyAccessRole::Admin).await;
    let (_, bystander) = company_person(&persistence, company, CompanyAccessRole::Member).await;
    let from_reviewer = authored_by(&persistence, company, reviewer.as_uuid()).await;
    let from_bystander = authored_by(&persistence, company, bystander.as_uuid()).await;
    let scope = ActivationRequest {
        company: CompanyId::new(company),
        run: RunId::new(Uuid::new_v4()),
        execution: ExecutionId::new(Uuid::new_v4()),
        job: WorkflowJobId(Uuid::new_v4()),
    };
    let reviewers = PreparedReviewers::Synchronous {
        reviewers: vec![Reviewer {
            principal_id: reviewer.as_uuid(),
            email: "reviewer@example.test".into(),
            decision_email: false,
        }],
        composed: Vec::new(),
    };

    let mut tx = pool.begin().await.unwrap();
    for (kind, source, expected) in [
        (Some(Kind::PrivateChannel), from_bystander, true),
        (Some(Kind::StandardChannel), from_bystander, true),
        (Some(Kind::DirectMessage), from_reviewer, true),
        (Some(Kind::DirectMessage), from_bystander, false),
        (Some(Kind::PublicChannel), from_reviewer, false),
        (Some(Kind::WhatsappNumber), from_reviewer, false),
        (None, from_reviewer, false),
    ] {
        assert_eq!(
            card_audience_reviews_on(&mut tx, scope, kind, source, &reviewers)
                .await
                .unwrap(),
            expected,
            "{kind:?} from {}",
            if source == from_reviewer {
                "the reviewer"
            } else {
                "a bystander"
            }
        );
    }
    tx.rollback().await.unwrap();
}
