//! Builders for the canonical inbound vocabulary, so a test states the one fact it is about.
//!
//! Every field of an [`InboundEnvelope`] is validated, which is the point -- and would otherwise
//! make "a message from someone, saying something" twenty lines at each call site.

use crate::application::ports::thread::ProtocolExtension;
use crate::entities::auth::AuthVerdict;
use crate::entities::correlation::CorrelationId;
use crate::entities::email_message::EmailMessageMetadata;
use crate::entities::transport::ChannelBindingId;
use crate::entities::transport::ExternalMessageKey;
use crate::entities::transport::ExternalThreadKey;
use crate::entities::transport::IdentityNamespace;
use crate::entities::transport::IdentitySubject;
use crate::entities::transport::QualifiedIdentity;
use crate::entities::transport::TransportKind;
use crate::entities::value_objects::MessageId;
use crate::transport::AddressedIdentity;
use crate::transport::BoundedVec;
use crate::transport::CanonicalContent;
use crate::transport::EmailIngressFacts;
use crate::transport::InboundDraft;
use crate::transport::InboundEnvelope;
use crate::transport::IngressDirectives;
use crate::transport::IngressPolicyFacts;
use crate::transport::RecipientRole;

/// The delivery part an internal hop claims, for a test whose commit is a double that records the
/// claim rather than proving it against stored rows.
pub fn relay_proof(company_id: uuid::Uuid) -> crate::transport::InternalRelayProof {
    crate::transport::InternalRelayProof::claiming(
        company_id,
        crate::entities::transport::DeliveryId::random(),
        crate::transport::PartIndex::new(0),
    )
}

/// One email address as the qualified identity the platform stores it as.
pub fn email_identity(address: &str) -> QualifiedIdentity {
    QualifiedIdentity::new(
        TransportKind::Email,
        IdentityNamespace::parse("email").expect("the constant namespace is valid"),
        IdentitySubject::parse(address.trim().to_ascii_lowercase())
            .expect("a test address is a valid subject"),
    )
}

/// A message that arrived over verified mail, with a DMARC pass and nothing else remarkable.
pub fn draft_from(sender: &str, subject: &str, body: &str) -> InboundDraft {
    let rfc_id = MessageId::from(format!("<{}@example.test>", uuid::Uuid::new_v4()));
    let metadata = EmailMessageMetadata::new(rfc_id.clone());
    InboundDraft {
        sent_at: None,
        author_display: None,
        direct_parent_message_key: None,
        event_key: None,
        message_key: ExternalMessageKey::parse(rfc_id.as_str()).expect("a valid message key"),
        thread_key: ExternalThreadKey::parse(rfc_id.as_str()).expect("a valid thread key"),
        reply_message_keys: BoundedVec::empty(),
        reply_thread_keys: BoundedVec::empty(),
        author: email_identity(sender),
        addressed: BoundedVec::empty(),
        content: CanonicalContent::parse(subject, body).expect("bounded test content"),
        attachments: BoundedVec::empty(),
        directives: IngressDirectives::default(),
        policy: IngressPolicyFacts::Email(EmailIngressFacts {
            spf: AuthVerdict::Pass,
            dkim: AuthVerdict::Pass,
            dmarc: AuthVerdict::Pass,
            spam_score: None,
        }),
        correlation_id: CorrelationId::new(),
        extension: ProtocolExtension::email(metadata),
    }
}

/// The same message, already bound to an arbitrary interface.
pub fn envelope_from(sender: &str, subject: &str, body: &str) -> InboundEnvelope {
    draft_from(sender, subject, body).bind(ChannelBindingId::random())
}

/// Address a draft to one handle, so a test can exercise the recipient projection.
pub fn addressed_to(mut draft: InboundDraft, role: RecipientRole, address: &str) -> InboundDraft {
    let mut addressed = draft.addressed.into_inner();
    addressed.push(AddressedIdentity::new(role, email_identity(address)));
    draft.addressed = BoundedVec::parse("addressed identities", addressed)
        .expect("a test addresses fewer handles than the bound");
    draft
}
