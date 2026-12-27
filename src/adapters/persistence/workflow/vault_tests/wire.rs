use super::*;
use crate::adapters::persistence::workflow::integration_authority::retained_sandbox_http_authority_for_test;
use crate::application::integrations::wire::test_transport::{Fault, SerializationGateway};
use crate::entities::company::SandboxKind;

#[tokio::test]
async fn integration_service_contract_http_static_methods_keep_native_effect_and_redaction() {
    for (app, method) in [("static-bearer", "bearer"), ("static-api-key", "X-API-Key")] {
        let (setup, vault, account) = Box::pin(fixture(app)).await;
        let transport =
            ScriptedTransport::new("execution-private-sentinel", method, Delivery::Accepted);
        let gateway = Arc::new(SerializationGateway::new(
            super::gateway(&vault, transport.clone()),
            account.owner,
            Fault::None,
        ));
        Box::pin(assert_retained_sandbox_http_contexts_refused(
            &setup,
            gateway.as_ref(),
        ))
        .await;
        assert_eq!(transport.preparations.load(Ordering::SeqCst), 0);
        assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
        let runtime = HttpRuntime::with_integrations(
            setup.fixture.persistence.clone(),
            HttpDestinationPolicy::default(),
            lease(),
            None,
            gateway,
        );
        let result = Box::pin(runtime.run(&setup.kind, &setup.claim))
            .await
            .completed_result()
            .unwrap();
        assert!(
            !serde_json::to_string(&result)
                .unwrap()
                .contains("execution-private-sentinel")
        );
        assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            action_counts(&setup.fixture).await,
            ActionCounts {
                dispatches: 1,
                entries: 1,
                receipts: 1
            }
        );
    }
}

async fn assert_retained_sandbox_http_contexts_refused(
    setup: &Setup,
    gateway: &dyn ExecutionGateway,
) {
    let p = &setup.fixture.persistence;
    let (invocation, context) = prepared(setup).await;
    let intent = ActionService::new(p.clone())
        .prepare_step(
            p.http_step_request(&setup.claim, &setup.kind)
                .await
                .unwrap(),
        )
        .await
        .unwrap();
    for kind in [SandboxKind::Interactive, SandboxKind::Attempt] {
        let (company, _, _) = Box::pin(
            super::super::sandbox_binding_setup_tests::active_sandbox_desk_binding(
                &setup.fixture,
                kind,
            ),
        )
        .await;
        // Model a retained callback carrying the original live grant and operation projection,
        // but an actual sandbox acting scope. Ordinary sandbox preparation cannot produce this.
        let mut fence = setup.claim.fence;
        fence.scope.company = company;
        let mut retained = context.clone();
        retained.authority = retained_sandbox_http_authority_for_test(
            p,
            ActionDispatchRequest {
                subject: intent.approval_subject(),
                fence,
                lease: lease(),
            },
            invocation.clone(),
            setup.fixture.target.actor.user_id(),
        )
        .await;
        assert!(matches!(
            gateway
                .execute_http(invocation.clone(), retained)
                .await
                .unwrap(),
            ExecutionOutcome::PreDispatch {
                failure: PreDispatchFailure::Denied
            }
        ));
    }
}

#[tokio::test]
async fn integration_service_contract_http_local_cancel_is_not_replaced_by_decoded_context() {
    let (setup, vault, account) = Box::pin(fixture("static-bearer")).await;
    let transport =
        ScriptedTransport::new("execution-private-sentinel", "bearer", Delivery::Accepted);
    let gateway = Arc::new(SerializationGateway::new(
        super::gateway(&vault, transport.clone()),
        account.owner,
        Fault::CancelBeforeDispatch,
    ));
    let runtime = HttpRuntime::with_integrations(
        setup.fixture.persistence.clone(),
        HttpDestinationPolicy::default(),
        lease(),
        None,
        gateway,
    );
    assert!(
        Box::pin(runtime.run(&setup.kind, &setup.claim))
            .await
            .completed_result()
            .is_err()
    );
    assert_eq!(transport.preparations.load(Ordering::SeqCst), 0);
    assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        action_counts(&setup.fixture).await,
        ActionCounts {
            dispatches: 0,
            entries: 0,
            receipts: 0
        }
    );
}
