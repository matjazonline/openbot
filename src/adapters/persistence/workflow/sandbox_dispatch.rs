use super::*;
use crate::{
    adapters::persistence::sandbox_effects,
    app_error::SandboxFailure,
    application::workflow::{
        actions::*,
        lease::{LeasePolicy, WorkflowFence},
    },
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use tokio::time::Instant;

#[async_trait]
impl SandboxEffectDispatcher for PostgresPersistence {
    async fn dispatch_sandbox_action(
        &self,
        request: &ActionDispatchRequest,
    ) -> AppResult<Option<ActionReceipt>> {
        let Some(mut tx) = begin_sandbox(self, request.fence, request.lease).await? else {
            return Ok(None);
        };
        let action = load_owned_intent_on(&mut tx, request).await?;
        agent_origin::current_on(&mut tx, action.request()).await?;
        let resource = match &action.request().target {
            ActionTarget::Connection { resource_kind, .. }
            | ActionTarget::Local { resource_kind, .. } => resource_kind,
        };
        let kind = match (
            resource.as_str(),
            action.request().context.sandbox_integration,
        ) {
            ("http" | "mcp", true) => SandboxEffectKind::Integration,
            ("http", false) => SandboxEffectKind::Http,
            ("mcp", false) => SandboxEffectKind::Mcp,
            _ => return Err(SandboxFailure::UnsupportedEffect.into()),
        };
        let result = capture_on(
            &mut tx,
            request.fence,
            Capture {
                kind,
                key: request.subject.invocation.as_uuid().to_string(),
                operation: action.operation_key().as_str(),
                arguments: &action.request().arguments,
                argument_digest: action.argument_digest().as_str(),
            },
            |result, _| validate_action_result(&action, result),
        )
        .await?;
        tx.commit().await?;
        Ok(Some(ActionReceipt {
            subject: request.subject.clone(),
            result: result?,
        }))
    }

    async fn dispatch_sandbox_step(
        &self,
        fence: WorkflowFence,
        lease: LeasePolicy,
        kind: SandboxEffectKind,
        operation: &'static str,
        arguments: &Value,
    ) -> AppResult<Option<Value>> {
        let Some(mut tx) = begin_sandbox(self, fence, lease).await? else {
            return Ok(None);
        };
        let (key, digest) =
            sandbox_step_fixture_identity(fence.scope.execution, operation, arguments)?;
        let result = capture_on(
            &mut tx,
            fence,
            Capture {
                kind,
                key,
                operation,
                arguments,
                argument_digest: digest.as_str(),
            },
            |result, level| {
                if matches!(kind, SandboxEffectKind::Memory) {
                    validate_memory_result(operation, &result, level)?;
                }
                Ok(result)
            },
        )
        .await?;
        tx.commit().await?;
        Ok(Some(result?))
    }
}

pub(super) async fn load_owned_intent_on(
    db: &mut PgConnection,
    request: &ActionDispatchRequest,
) -> AppResult<FrozenAction> {
    let scope = request.scope();
    let operation: Value = sqlx::query_scalar(
        "SELECT operation FROM workflow_action_intents
          WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND id=$4 AND argument_digest=$5 FOR UPDATE",
    )
    .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
    .bind(request.subject.invocation.as_uuid()).bind(request.subject.argument_digest.as_str())
    .fetch_optional(db).await?.ok_or_else(missing)?;
    let action = FrozenAction::restore(operation)?;
    if action.scope() != scope || action.argument_digest() != &request.subject.argument_digest {
        return Err(conflict());
    }
    Ok(action)
}

async fn begin_sandbox(
    store: &PostgresPersistence,
    fence: WorkflowFence,
    policy: LeasePolicy,
) -> AppResult<Option<Transaction<'static, Postgres>>> {
    let scope = fence.scope;
    let production: bool =
        sqlx::query_scalar("SELECT public.company_is_production(id) FROM companies WHERE id=$1")
            .bind(scope.company.as_uuid())
            .fetch_optional(store.pool())
            .await?
            .ok_or_else(missing)?;
    if production {
        return Ok(None);
    }
    let mut tx = store.pool().begin().await?;
    lease::lock_lease_company_on(&mut tx, scope.company).await?;
    sandbox_run::require_live_on(&mut tx, scope.company, scope.run).await?;
    if !lease::lock_fence(&mut tx, fence, policy.attempt_bound()).await?
        || lease::live_window(&mut tx, fence, Instant::now())
            .await?
            .is_none()
    {
        return Err(conflict());
    }
    Ok(Some(tx))
}

struct Capture<'a> {
    kind: SandboxEffectKind,
    key: String,
    operation: &'a str,
    arguments: &'a Value,
    argument_digest: &'a str,
}

/// Called in the same transaction that owns the native workflow fence and applies the result.
pub(in crate::adapters::persistence::workflow) async fn capture_memory_on(
    db: &mut PgConnection,
    fence: WorkflowFence,
    key: String,
    operation: &'static str,
    arguments: &Value,
    validate_result: impl FnOnce(Value) -> AppResult<Value>,
) -> AppResult<Result<Value, SandboxFailure>> {
    let encoded = serde_json::to_vec(arguments).map_err(|_| SandboxFailure::UnexpectedFixture)?;
    let argument_digest = format!("{:x}", Sha256::digest(encoded));
    capture_on(
        db,
        fence,
        Capture {
            kind: SandboxEffectKind::Memory,
            key,
            operation,
            arguments,
            argument_digest: &argument_digest,
        },
        |value, _| validate_result(value),
    )
    .await
}

async fn capture_on(
    db: &mut PgConnection,
    fence: WorkflowFence,
    capture: Capture<'_>,
    validate_result: impl FnOnce(Value, i16) -> AppResult<Value>,
) -> AppResult<Result<Value, SandboxFailure>> {
    let scope = fence.scope;
    let company = scope.company.as_uuid();
    let kind = capture.kind.as_str();
    sandbox_effects::lock_owner_on(db, company).await?;
    let previous: Option<(String, Value)> = sqlx::query_as(
        "SELECT operation,payload FROM sandbox_intercepted_effects
          WHERE company_id=$1 AND kind=$2 AND logical_key=$3",
    )
    .bind(company)
    .bind(kind)
    .bind(&capture.key)
    .fetch_optional(&mut *db)
    .await?;
    if let Some((operation, payload)) = previous {
        if operation != capture.operation
            || payload["argument_digest"].as_str() != Some(capture.argument_digest)
        {
            return Err(SandboxFailure::UnexpectedFixture.into());
        }
        return Ok(read_result(&payload));
    }
    if sandbox_effects::at_capacity_on(db, company).await? {
        return Ok(Err(SandboxFailure::CaptureLimit));
    }

    let fixture: Option<(String, String, Value, i16, bool)> = sqlx::query_as(
        "SELECT fixture.operation,fixture.argument_digest,fixture.result,
                fixture.content_level::smallint,
                fixture.content_level <= run.content_level
           FROM sandbox_effect_fixtures AS fixture
           JOIN workflow_runs AS run ON run.company_id=fixture.company_id AND run.id=fixture.run_id
          WHERE fixture.company_id=$1 AND fixture.run_id=$2 AND fixture.execution_id=$3
            AND fixture.kind=$4 AND fixture.logical_key=$5",
    )
    .bind(company)
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(kind)
    .bind(&capture.key)
    .fetch_optional(&mut *db)
    .await?;
    let result = match fixture {
        Some((operation, digest, result, level, true))
            if operation == capture.operation && digest == capture.argument_digest =>
        {
            validate_result(result, level).map_err(|_| SandboxFailure::UnexpectedFixture)
        }
        None => Err(SandboxFailure::NoFixture),
        _ => Err(SandboxFailure::UnexpectedFixture),
    };
    let mut payload = json!({
        "version": 1,
        "argument_digest": capture.argument_digest,
        "arguments": safe_arguments(capture.arguments, matches!(capture.kind, SandboxEffectKind::Http | SandboxEffectKind::Integration)),
    });
    write_result(&mut payload, &result);
    let bytes: i32 = sqlx::query_scalar("SELECT octet_length($1::jsonb::text)")
        .bind(&payload)
        .fetch_one(&mut *db)
        .await?;
    if bytes > 65536 {
        return Ok(Err(SandboxFailure::CaptureLimit));
    }

    sqlx::query(
        "INSERT INTO sandbox_intercepted_effects
             (company_id,kind,logical_key,operation,run_id,execution_id,turn_id,
              source_run_id,source_execution_id,source_turn_id,content_level,payload)
         SELECT run.company_id,$4,$5,$6,run.id,$3,turn.id,run.id,$3,turn.id,run.content_level,$7
           FROM workflow_runs AS run
           LEFT JOIN room_turns AS turn ON turn.company_id=run.company_id AND turn.run_id=run.id
          WHERE run.company_id=$1 AND run.id=$2",
    )
    .bind(company)
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(kind)
    .bind(&capture.key)
    .bind(capture.operation)
    .bind(payload)
    .execute(&mut *db)
    .await?;
    Ok(result)
}

pub(in crate::adapters::persistence) fn sandbox_step_fixture_identity(
    execution: crate::domain::workflow::ExecutionId,
    operation: &str,
    arguments: &Value,
) -> AppResult<(
    String,
    crate::application::workflow::actions::ArgumentDigest,
)> {
    let encoded = serde_json::to_vec(arguments).map_err(|_| SandboxFailure::UnexpectedFixture)?;
    let digest = format!("{:x}", Sha256::digest(encoded));
    let digest = serde_json::from_value(Value::String(digest))
        .map_err(|_| SandboxFailure::UnexpectedFixture)?;
    Ok((format!("{}:{operation}", execution.as_uuid()), digest))
}

pub(in crate::adapters::persistence) fn validate_memory_result(
    operation: &str,
    result: &Value,
    ceiling: i16,
) -> AppResult<()> {
    let field = match operation {
        "memory.load" => "exposed_level",
        "memory.save" => "access_level",
        _ => return Err(SandboxFailure::UnsupportedEffect.into()),
    };
    let level = result[field]
        .as_i64()
        .filter(|level| (0..=i64::from(ceiling)).contains(level))
        .ok_or(SandboxFailure::UnexpectedFixture)?;
    if operation == "memory.load"
        && result["items"].as_array().is_none_or(|items| {
            items.iter().any(|item| {
                item["access_level"]
                    .as_i64()
                    .is_none_or(|item| !(0..=level).contains(&item))
            })
        })
    {
        return Err(SandboxFailure::UnexpectedFixture.into());
    }
    Ok(())
}

fn safe_arguments(value: &Value, redact_request_paths: bool) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter_map(|(name, value)| {
                    let lower = name.to_ascii_lowercase().replace('-', "_");
                    if lower.contains("authorization")
                        || lower.contains("credential")
                        || lower.contains("secret")
                        || lower.contains("token")
                        || lower.contains("password")
                        || lower.contains("api_key")
                        || matches!(
                            lower.as_str(),
                            "cookie" | "set_cookie" | "headers" | "query"
                        )
                    {
                        return None;
                    }
                    let value = match (redact_request_paths, lower.as_str(), value) {
                        (true, "path", Value::String(path)) if path.starts_with('/') => {
                            let path = path.split(['?', '#']).next().unwrap_or_default();
                            Value::String(crate::services::harness::sanitize_text(path, None))
                        }
                        _ => safe_arguments(value, redact_request_paths),
                    };
                    Some((name.clone(), value))
                })
                .collect(),
        ),
        Value::Array(values) => Value::Array(
            values
                .iter()
                .map(|value| safe_arguments(value, redact_request_paths))
                .collect(),
        ),
        Value::String(text) => {
            let clean = crate::services::harness::sanitize_text(text, None);
            if let Ok(mut url) = url::Url::parse(&clean)
                && matches!(url.scheme(), "http" | "https")
            {
                let _ = url.set_username("");
                let _ = url.set_password(None);
                url.set_query(None);
                url.set_fragment(None);
                return Value::String(url.into());
            }
            Value::String(clean)
        }
        other => other.clone(),
    }
}

fn write_result(payload: &mut Value, result: &Result<Value, SandboxFailure>) {
    match result {
        Ok(value) => {
            payload["outcome"] = json!("fixture");
            payload["result"] = value.clone();
        }
        Err(error) => payload["outcome"] = json!(error.code()),
    }
}

fn read_result(payload: &Value) -> Result<Value, SandboxFailure> {
    match payload["outcome"].as_str() {
        Some("fixture") => payload
            .get("result")
            .cloned()
            .ok_or(SandboxFailure::UnexpectedFixture),
        Some("sandbox_no_fixture") => Err(SandboxFailure::NoFixture),
        _ => Err(SandboxFailure::UnexpectedFixture),
    }
}
