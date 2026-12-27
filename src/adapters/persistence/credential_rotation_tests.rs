//! Database-backed tests for the credential inventory.
//!
//! The fixtures use production company rows and session-local credential tables. The local
//! tables allow tests to represent corrupted envelopes and competing legacy ciphertext writes.

use secrecy::{ExposeSecret, SecretString};
use sqlx::Executor;

use super::*;
use crate::adapters::persistence::test_support::{OwnDatabase, own_database};

async fn isolated_connection() -> Option<(OwnDatabase, PgConnection, Uuid)> {
    use crate::use_cases::{
        company::{CompanyPersistence, CompanyWrite},
        user::UserPersistence,
    };

    let database = own_database().await?;
    let persistence = PostgresPersistence::new(database.pool.clone());
    let owner = persistence
        .create_user("rotator", "rotator@example.test", "hash")
        .await
        .unwrap();
    let company = persistence
        .create(
            owner.id,
            CompanyWrite {
                name: "Rotation production".into(),
                slug: "rotation-prod".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let options = database.pool.connect_options();
    let mut connection = PgConnection::connect_with(&options)
        .await
        .expect("an isolated credential-rotation test connection");
    isolated_rotation_tables(&mut connection).await;
    Some((database, connection, company.id))
}

async fn isolated_rotation_tables(connection: &mut PgConnection) {
    // Keep actual tenant identity and let inventory inspect a local credential fixture.
    for statement in [
        crate::adapters::persistence::integrations::inventory::ISOLATED_TABLE_SQL,
        crate::adapters::persistence::integrations::connect::inventory::ISOLATED_TABLE_SQL,
        r#"CREATE TEMPORARY TABLE company_typesafe_connections (
               company_id UUID NOT NULL, id UUID NOT NULL, envelope TEXT NOT NULL,
               PRIMARY KEY (company_id, id)
           ) ON COMMIT PRESERVE ROWS"#,
        r#"CREATE TEMPORARY TABLE workflow_http_credentials (
               company_id UUID NOT NULL, connection_id UUID NOT NULL, envelope TEXT NOT NULL,
               PRIMARY KEY (company_id, connection_id)
           ) ON COMMIT PRESERVE ROWS"#,
        r#"CREATE TEMPORARY TABLE company_mcp_credentials (
               company_id UUID NOT NULL,
               connection_id UUID NOT NULL,
               envelope TEXT NOT NULL,
               PRIMARY KEY (company_id, connection_id)
           ) ON COMMIT PRESERVE ROWS"#,
        r#"CREATE TEMPORARY TABLE company_model_connections (
               company_id UUID NOT NULL,
               provider TEXT NOT NULL,
               api_key TEXT NOT NULL,
               updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
               PRIMARY KEY (company_id, provider)
           ) ON COMMIT PRESERVE ROWS"#,
        r#"CREATE TEMPORARY TABLE integration_installations (
               id UUID NOT NULL,
               company_id UUID NOT NULL,
               transport TEXT NOT NULL,
               PRIMARY KEY (company_id, id)
           ) ON COMMIT PRESERVE ROWS"#,
        r#"CREATE TEMPORARY TABLE integration_credentials (
               company_id UUID NOT NULL,
               installation_id UUID NOT NULL,
               credential_kind TEXT NOT NULL,
               envelope TEXT NOT NULL,
               updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
               PRIMARY KEY (company_id, installation_id, credential_kind)
           ) ON COMMIT PRESERVE ROWS"#,
        r#"CREATE TEMPORARY TABLE memory_namespaces (
               company_id UUID NOT NULL,
               id UUID NOT NULL,
               credential_envelope TEXT,
               PRIMARY KEY (company_id, id)
           ) ON COMMIT PRESERVE ROWS"#,
        r#"CREATE TEMPORARY TABLE company_resend_api_integrations (
               company_id UUID PRIMARY KEY,
               webhook_token TEXT NOT NULL,
               api_key TEXT NOT NULL,
               signing_secret TEXT NOT NULL,
               authserv_id TEXT NOT NULL,
               enabled BOOLEAN NOT NULL DEFAULT TRUE,
               updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
           ) ON COMMIT PRESERVE ROWS"#,
    ] {
        connection
            .execute(statement)
            .await
            .expect("a session-local credential table");
    }
}

/// One installation plus one sealed bot token, in the session-local tables.
async fn insert_integration_credential(
    connection: &mut PgConnection,
    cipher: &CredentialCipher,
    company_id: Uuid,
    secret: &str,
) -> (Uuid, CredentialContext) {
    let installation_id = Uuid::new_v4();
    let context = CredentialContext::integration_credential(
        company_id,
        installation_id,
        TransportKind::Slack,
        IntegrationCredentialKind::BotAccessToken,
    );
    sqlx::query(
        r#"INSERT INTO integration_installations (id, company_id, transport)
           VALUES ($1, $2, 'slack')"#,
    )
    .bind(installation_id)
    .bind(company_id)
    .execute(&mut *connection)
    .await
    .expect("the installation fixture is insertable");
    sqlx::query(
        r#"INSERT INTO integration_credentials
               (company_id, installation_id, credential_kind, envelope)
           VALUES ($1, $2, 'bot_access_token', $3)"#,
    )
    .bind(company_id)
    .bind(installation_id)
    .bind(
        cipher
            .seal_envelope(&context, &SecretString::from(secret.to_string()))
            .unwrap(),
    )
    .execute(&mut *connection)
    .await
    .expect("the integration credential fixture is insertable");
    (installation_id, context)
}

/// One company's Resend row: two sealed secrets in two columns, as the product stores them.
async fn insert_resend_api_integration(
    connection: &mut PgConnection,
    cipher: &CredentialCipher,
    company_id: Uuid,
    api_key: &str,
    signing_secret: &str,
) {
    let seal = |kind, secret: &str| {
        cipher
            .seal_envelope(
                &CredentialContext::company_resend_api_credential(company_id, kind),
                &SecretString::from(secret.to_string()),
            )
            .unwrap()
    };
    sqlx::query(
        r#"INSERT INTO company_resend_api_integrations
               (company_id, webhook_token, api_key, signing_secret, authserv_id)
           VALUES ($1, $2, $3, $4, 'resend.com')"#,
    )
    .bind(company_id)
    .bind(Uuid::new_v4().simple().to_string())
    .bind(seal(ResendApiCredentialKind::ApiKey, api_key))
    .bind(seal(ResendApiCredentialKind::SigningSecret, signing_secret))
    .execute(connection)
    .await
    .expect("the Resend integration fixture is insertable");
}

async fn insert_credential(
    connection: &mut PgConnection,
    company_id: Uuid,
    provider: &str,
    api_key: &str,
) {
    sqlx::query(
        r#"INSERT INTO company_model_connections (company_id, provider, api_key)
           VALUES ($1, $2, $3)"#,
    )
    .bind(company_id)
    .bind(provider)
    .bind(api_key)
    .execute(connection)
    .await
    .expect("the credential fixture is insertable");
}

fn rotation_ciphers() -> (CredentialCipher, CredentialCipher) {
    let keys = [(1, [42_u8; 32]), (2, [84_u8; 32])];
    (
        CredentialCipher::for_test_with_keys(&keys, 1),
        CredentialCipher::for_test_with_keys(&keys, 2),
    )
}

async fn simulated_rotation_command(
    connection: &mut PgConnection,
    cipher: &CredentialCipher,
) -> AppResult<CredentialRotationReport> {
    if !try_acquire_rotation_lock(connection).await? {
        return Err(AppError::Conflict(
            "Another credential rotation currently owns the database lock".into(),
        ));
    }
    // Keep the ownership window open long enough for the competing command to reach the lock.
    sqlx::query("SELECT pg_sleep(0.05)")
        .execute(&mut *connection)
        .await
        .map_err(AppError::from)?;
    let result = rotate_locked(connection, cipher).await;
    release_rotation_lock(connection).await?;
    result
}

#[tokio::test]
async fn two_competing_rotation_commands_have_exactly_one_owner() {
    let Some((database, mut first, company)) = isolated_connection().await else {
        return;
    };
    let mut second = PgConnection::connect_with(&database.pool.connect_options())
        .await
        .unwrap();
    isolated_rotation_tables(&mut second).await;
    let (old_writer, rotator) = rotation_ciphers();
    insert_credential(
        &mut first,
        company,
        "openai",
        &old_writer.encrypt("first").unwrap(),
    )
    .await;
    insert_credential(
        &mut second,
        company,
        "openai",
        &old_writer.encrypt("second").unwrap(),
    )
    .await;

    let (first_result, second_result) = tokio::join!(
        simulated_rotation_command(&mut first, &rotator),
        simulated_rotation_command(&mut second, &rotator)
    );

    let outcomes = [first_result, second_result];
    assert_eq!(outcomes.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        outcomes
            .iter()
            .filter(|result| matches!(result, Err(AppError::Conflict(_))))
            .count(),
        1
    );
}

#[tokio::test]
async fn stale_rotation_ciphertext_cannot_clobber_a_normal_write() {
    let Some((_database, mut connection, company_id)) = isolated_connection().await else {
        return;
    };
    let (old_writer, rotator) = rotation_ciphers();
    insert_credential(
        &mut connection,
        company_id,
        "openai",
        &old_writer.encrypt("before-race").unwrap(),
    )
    .await;
    let stale_rows =
        fetch_credential_batch(&mut connection, CredentialTable::ModelConnections, None)
            .await
            .unwrap();
    let replacement = rotator.encrypt("normal-writer-wins").unwrap();
    sqlx::query(
        r#"UPDATE company_model_connections
           SET api_key = $3
           WHERE company_id = $1 AND provider = $2"#,
    )
    .bind(company_id)
    .bind("openai")
    .bind(&replacement)
    .execute(&mut connection)
    .await
    .unwrap();

    let outcome = rotate_credential_batch(&mut connection, &rotator, stale_rows)
        .await
        .unwrap();
    let stored: String =
        sqlx::query_scalar("SELECT api_key FROM company_model_connections WHERE company_id = $1")
            .bind(company_id)
            .fetch_one(&mut connection)
            .await
            .unwrap();

    assert_eq!(outcome.rotated, 0);
    assert_eq!(outcome.cas_conflicts, 1);
    assert_eq!(stored, replacement);
}

#[tokio::test]
async fn a_late_old_writer_is_found_by_the_next_complete_pass() {
    let Some((_database, mut connection, company_id)) = isolated_connection().await else {
        return;
    };
    let (old_writer, rotator) = rotation_ciphers();
    insert_credential(
        &mut connection,
        company_id,
        "openai",
        &old_writer.encrypt("first").unwrap(),
    )
    .await;
    let first_pass = run_rotation_pass(&mut connection, &rotator).await.unwrap();
    assert_eq!(first_pass.rotated, 1);

    insert_credential(
        &mut connection,
        company_id,
        "late-provider",
        &old_writer.encrypt("late").unwrap(),
    )
    .await;
    let report = rotate_locked(&mut connection, &rotator).await.unwrap();

    assert!(report.complete);
    assert_eq!(report.rotated, 1);
    assert_eq!(report.final_status.active_rows, 2);
    assert_eq!(report.final_status.old_rows, 0);
}

#[tokio::test]
async fn batches_are_bounded_and_a_second_rotation_is_idempotent() {
    let Some((_database, mut connection, company_id)) = isolated_connection().await else {
        return;
    };
    let (old_writer, rotator) = rotation_ciphers();
    for index in 0..205_u16 {
        insert_credential(
            &mut connection,
            company_id,
            &format!("provider-{index}"),
            &old_writer.encrypt("secret").unwrap(),
        )
        .await;
    }

    let first_batch =
        fetch_credential_batch(&mut connection, CredentialTable::ModelConnections, None)
            .await
            .unwrap();
    assert_eq!(first_batch.len(), CREDENTIAL_BATCH_SIZE as usize);
    let first = rotate_locked(&mut connection, &rotator).await.unwrap();
    let second = rotate_locked(&mut connection, &rotator).await.unwrap();

    assert!(first.complete);
    assert_eq!(first.rotated, 205);
    assert!(first.batches >= 6);
    assert!(second.complete);
    assert_eq!(second.rotated, 0);
    assert_eq!(second.cas_conflicts, 0);
}

#[tokio::test]
async fn status_and_rotation_reject_malformed_and_unavailable_rows() {
    let Some((_database, mut connection, company_id)) = isolated_connection().await else {
        return;
    };
    let (old_writer, rotator) = rotation_ciphers();
    let unavailable =
        old_writer
            .encrypt("unavailable")
            .unwrap()
            .replacen("enc:v1:1:", "enc:v1:3:", 1);
    insert_credential(&mut connection, company_id, "openai", "plaintext").await;
    insert_credential(&mut connection, company_id, "other-provider", &unavailable).await;

    let status = credential_status_on_connection(&mut connection, &rotator)
        .await
        .unwrap();
    let report = rotate_locked(&mut connection, &rotator).await.unwrap();

    assert_eq!(status.malformed_rows, 1);
    assert_eq!(status.unavailable_rows, 1);
    assert_eq!(status.unavailable_versions.get(&3), Some(&1));
    assert!(!status.is_valid());
    assert!(!report.complete);
    assert_eq!(report.invalid_rows, 2);
}

/// The inventory is not one table. A rotation that converges on model connections while
/// leaving every Slack token on a retired key is not a completed rotation, and the report
/// would say it was.
#[tokio::test]
async fn rotation_covers_integration_credentials_and_only_rewraps_them() {
    let Some((_database, mut connection, company_id)) = isolated_connection().await else {
        return;
    };
    let (old_writer, rotator) = rotation_ciphers();
    insert_credential(
        &mut connection,
        company_id,
        "openai",
        &old_writer.encrypt("model-key").unwrap(),
    )
    .await;
    let (installation_id, context) =
        insert_integration_credential(&mut connection, &old_writer, company_id, "xoxb-token").await;
    let before: String = stored_envelope(&mut connection, company_id, installation_id).await;

    let status = credential_status_on_connection(&mut connection, &rotator)
        .await
        .unwrap();
    let report = rotate_locked(&mut connection, &rotator).await.unwrap();
    let after: String = stored_envelope(&mut connection, company_id, installation_id).await;

    assert_eq!(status.total_rows, 2, "both tables are inventoried");
    assert_eq!(status.old_rows, 2);
    assert!(report.complete);
    assert_eq!(report.rotated, 2);
    assert_eq!(report.final_status.active_rows, 2);

    // Rewrapped, not re-encrypted: the payload field is byte-identical and the token still
    // opens under the new key.
    let payload = |envelope: &str| envelope.split(':').next_back().unwrap().to_string();
    assert_ne!(after, before);
    assert_eq!(payload(&after), payload(&before));
    assert_eq!(
        rotator
            .open_envelope(&context, &after)
            .unwrap()
            .expose_secret(),
        "xoxb-token"
    );
}

/// A tampered envelope must classify as malformed rather than rewrap cleanly into the new key
/// version, which is why rotation opens the payload instead of only unwrapping the data key.
#[tokio::test]
async fn a_tampered_integration_envelope_blocks_convergence() {
    let Some((_database, mut connection, _company)) = isolated_connection().await else {
        return;
    };
    let (old_writer, rotator) = rotation_ciphers();
    let company_id = Uuid::new_v4();
    let (installation_id, _) =
        insert_integration_credential(&mut connection, &old_writer, company_id, "xoxb-token").await;
    let intact = stored_envelope(&mut connection, company_id, installation_id).await;
    let mut fields: Vec<&str> = intact.split(':').collect();
    let corrupted_payload = format!("{}A", fields.pop().unwrap());
    fields.push(&corrupted_payload);
    sqlx::query("UPDATE integration_credentials SET envelope = $1 WHERE company_id = $2")
        .bind(fields.join(":"))
        .bind(company_id)
        .execute(&mut connection)
        .await
        .unwrap();

    let status = credential_status_on_connection(&mut connection, &rotator)
        .await
        .unwrap();
    let report = rotate_locked(&mut connection, &rotator).await.unwrap();

    assert_eq!(status.malformed_rows, 1);
    assert!(!status.is_valid());
    assert!(!report.complete);
    assert_eq!(report.rotated, 0);
}

async fn stored_envelope(
    connection: &mut PgConnection,
    company_id: Uuid,
    installation_id: Uuid,
) -> String {
    sqlx::query_scalar(
        r#"SELECT envelope FROM integration_credentials
           WHERE company_id = $1 AND installation_id = $2"#,
    )
    .bind(company_id)
    .bind(installation_id)
    .fetch_one(connection)
    .await
    .expect("the integration credential is readable")
}

/// The Resend row is the third table in the inventory, and its two columns are two credentials.
/// A rotation that converged on the other two while leaving every tenant's provider key on a
/// retired version would report itself complete, which is exactly the failure this pins down.
#[tokio::test]
async fn rotation_covers_both_resend_api_columns_of_one_row() {
    let Some((_database, mut connection, _company)) = isolated_connection().await else {
        return;
    };
    let (old_writer, rotator) = rotation_ciphers();
    let company_id = Uuid::new_v4();
    insert_resend_api_integration(
        &mut connection,
        &old_writer,
        company_id,
        "re_api_key",
        "whsec_signing",
    )
    .await;

    let status = credential_status_on_connection(&mut connection, &rotator)
        .await
        .unwrap();
    assert_eq!(status.total_rows, 2, "one row holds two credentials");
    assert_eq!(status.old_rows, 2);

    let report = rotate_locked(&mut connection, &rotator).await.unwrap();
    assert!(report.complete);
    assert_eq!(report.rotated, 2);

    // Each column rotated in place, still opening under its own context: rewrapping the API key
    // into the signing secret's column would be a swap this assertion would catch.
    for (kind, expected) in [
        (ResendApiCredentialKind::ApiKey, "re_api_key"),
        (ResendApiCredentialKind::SigningSecret, "whsec_signing"),
    ] {
        let stored: String = sqlx::query_scalar(&format!(
            "SELECT {} FROM company_resend_api_integrations WHERE company_id = $1",
            kind.as_str()
        ))
        .bind(company_id)
        .fetch_one(&mut connection)
        .await
        .expect("the rotated credential is readable");
        assert_eq!(
            rotator
                .open_envelope(
                    &CredentialContext::company_resend_api_credential(company_id, kind),
                    &stored
                )
                .unwrap()
                .expose_secret(),
            expected,
            "{kind:?}"
        );
    }
}

/// The keyset for this table is `(company_id, kind)`, not the row's primary key alone: a cursor
/// that only carried the company would step over the second column of every row it visited.
#[tokio::test]
async fn the_resend_api_keyset_walks_both_columns_of_every_row() {
    let Some((_database, mut connection, _company)) = isolated_connection().await else {
        return;
    };
    let (old_writer, rotator) = rotation_ciphers();
    for index in 0..60_u16 {
        insert_resend_api_integration(
            &mut connection,
            &old_writer,
            Uuid::from_u128(u128::from(index) + 1),
            "re_api_key",
            "whsec_signing",
        )
        .await;
    }

    let first_batch = fetch_credential_batch(
        &mut connection,
        CredentialTable::CompanyResendApiIntegrations,
        None,
    )
    .await
    .unwrap();
    // 120 credentials, taken a bounded batch at a time rather than two per fetched row.
    assert_eq!(first_batch.len(), CREDENTIAL_BATCH_SIZE as usize);

    let report = rotate_locked(&mut connection, &rotator).await.unwrap();
    assert!(report.complete);
    assert_eq!(report.rotated, 120);
    assert_eq!(report.final_status.active_rows, 120);
}

#[tokio::test]
async fn rotation_covers_company_mcp_credentials_with_tenant_bound_envelopes() {
    let Some((_database, mut connection, company)) = isolated_connection().await else {
        return;
    };
    let (old_writer, rotator) = rotation_ciphers();
    let id = Uuid::new_v4();
    let context = CredentialContext::company_mcp_credential(company, id);
    let sealed = old_writer
        .seal_envelope(&context, &SecretString::from("mcp-token"))
        .unwrap();
    sqlx::query(
        "INSERT INTO company_mcp_credentials(company_id,connection_id,envelope) VALUES($1,$2,$3)",
    )
    .bind(company)
    .bind(id)
    .bind(&sealed)
    .execute(&mut connection)
    .await
    .unwrap();
    let report = rotate_locked(&mut connection, &rotator).await.unwrap();
    assert!(report.complete);
    assert_eq!(report.rotated, 1);
    let stored: String = sqlx::query_scalar(
        "SELECT envelope FROM company_mcp_credentials WHERE company_id=$1 AND connection_id=$2",
    )
    .bind(company)
    .bind(id)
    .fetch_one(&mut connection)
    .await
    .unwrap();
    assert_ne!(sealed, stored);
    assert_eq!(
        rotator
            .open_envelope(&context, &stored)
            .unwrap()
            .expose_secret(),
        "mcp-token"
    );
    assert!(
        rotator
            .open_envelope(
                &CredentialContext::company_mcp_credential(company, Uuid::new_v4()),
                &stored
            )
            .is_err()
    );
    assert_eq!(
        rotate_locked(&mut connection, &rotator)
            .await
            .unwrap()
            .rotated,
        0
    );
}

#[path = "credential_rotation_http_tests.rs"]
mod http_tests;

/// The memory client credentials arm (review p7b1 m2): keyset paging across a page boundary, a
/// rotation that reopens under the namespace-bound context, and the compare-and-swap rewrap.
#[tokio::test]
async fn rotation_covers_memory_client_credentials_with_namespace_bound_envelopes() {
    use crate::adapters::persistence::memory::inventory;
    let Some((_database, mut connection, _company)) = isolated_connection().await else {
        return;
    };
    let (old_writer, rotator) = rotation_ciphers();
    let company_id = Uuid::new_v4();
    let mut namespaces: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
    namespaces.sort();
    for (index, namespace) in namespaces.iter().enumerate() {
        let envelope = old_writer
            .seal_envelope(
                &CredentialContext::memory_client_credential(company_id, *namespace),
                &SecretString::from(format!("msk_cli_token_{index}")),
            )
            .unwrap();
        sqlx::query("INSERT INTO memory_namespaces (company_id, id, credential_envelope) VALUES ($1, $2, $3)")
            .bind(company_id).bind(namespace).bind(envelope).execute(&mut connection).await.unwrap();
    }
    // A namespace without a credential (provisioning or removing) is not inventoried.
    sqlx::query(
        "INSERT INTO memory_namespaces (company_id, id, credential_envelope) VALUES ($1, $2, NULL)",
    )
    .bind(company_id)
    .bind(Uuid::new_v4())
    .execute(&mut connection)
    .await
    .unwrap();

    let first = inventory::page(&mut connection, None, 2).await.unwrap();
    let last = first
        .last()
        .map(|entry| (entry.company_id, entry.namespace_id));
    let second = inventory::page(&mut connection, last, 2).await.unwrap();
    let walked: Vec<Uuid> = first
        .iter()
        .chain(&second)
        .map(|entry| entry.namespace_id)
        .collect();
    assert_eq!(walked, namespaces, "every credential once, in key order");
    assert_eq!(second.len(), 1);

    let report = rotate_locked(&mut connection, &rotator).await.unwrap();
    assert!(report.complete);
    assert_eq!(report.rotated, 3);
    for (index, namespace) in namespaces.iter().enumerate() {
        let stored: String = sqlx::query_scalar(
            "SELECT credential_envelope FROM memory_namespaces WHERE company_id = $1 AND id = $2",
        )
        .bind(company_id)
        .bind(namespace)
        .fetch_one(&mut connection)
        .await
        .unwrap();
        let context = CredentialContext::memory_client_credential(company_id, *namespace);
        assert_eq!(
            rotator
                .open_envelope(&context, &stored)
                .unwrap()
                .expose_secret(),
            format!("msk_cli_token_{index}")
        );
        // Bound to its namespace: another namespace's context does not open it.
        let swapped = CredentialContext::memory_client_credential(company_id, Uuid::new_v4());
        assert!(rotator.open_envelope(&swapped, &stored).is_err());
    }

    // A rewrap computed from a value that has since been reissued changes nothing.
    let target = namespaces[0];
    let mut transaction = sqlx::Connection::begin(&mut connection).await.unwrap();
    let stale = inventory::rewrap(
        &mut transaction,
        company_id,
        target,
        "enc:v2:stale",
        "enc:v2:new",
    )
    .await
    .unwrap();
    assert_eq!(stale.rows_affected(), 0);
    transaction.rollback().await.unwrap();
}
