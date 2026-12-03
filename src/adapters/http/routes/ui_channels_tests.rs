//! Desk forms use required ownership and map the Public checkbox to the canonical marker.
use super::*;

fn form(department_id: Option<&str>, public: bool) -> ChannelForm {
    ChannelForm {
        name: "Inbox".into(),
        description: None,
        slug: Some("inbox".into()),
        alias_slugs: None,
        participant_emails: None,
        confirm_spam_disabled: None,
        enabled: Some("true".into()),
        add_3rd_party: Some("true".into()),
        department_id: department_id.map(str::to_owned),
        public: public.then(|| "true".to_owned()),
    }
}

#[test]
fn access_mode_ui_owner_is_optional_in_a_write_but_cannot_be_cleared() {
    let department = Uuid::new_v4();
    let submitted = SubmittedChannel::new(form(Some(&department.to_string()), false));
    assert_eq!(
        submitted.write().unwrap().department_id,
        Some(DepartmentId::new(department))
    );
    assert_eq!(submitted.draft().department_id, Some(department));
    assert_eq!(
        SubmittedChannel::new(form(None, false))
            .write()
            .unwrap()
            .department_id,
        None
    );
    for invalid in ["", " ", "sales"] {
        assert!(matches!(
            SubmittedChannel::new(form(Some(invalid), false)).write(),
            Err(AppError::BadRequest(_))
        ));
    }
}

#[test]
fn access_mode_ui_public_checkbox_preserves_named_addresses_and_can_close_intake() {
    let mut opened = form(None, true);
    opened.participant_emails = Some("person@example.test".into());
    let opened = SubmittedChannel::new(opened);
    assert!(opened.write().unwrap().is_public());
    assert_eq!(
        opened.write().unwrap().participant_emails.unwrap(),
        ["person@example.test", "@public"]
    );
    let mut closed = form(None, false);
    closed.participant_emails = Some("person@example.test, @public".into());
    let closed = SubmittedChannel::new(closed);
    assert!(!closed.write().unwrap().is_public());
    assert_eq!(
        closed.write().unwrap().participant_emails.unwrap(),
        ["person@example.test"]
    );
}

/// UI-DEP-WS2-B3-F3: the department detail page's Configure link opens the desk's settings for
/// the department's managers: its lead, and a company admin who holds no grant on the
/// members-only desk and so cannot read it.
#[tokio::test]
async fn department_workspace_configure_opens_the_managed_desk_settings() {
    use super::super::authorization_test_support::Fixture;
    let Some(f) = Fixture::new().await else {
        return;
    };
    let delegation = f.delegation().await;
    for user in [&delegation.lead, &delegation.admin] {
        let workspace = Workspace {
            company_use_cases: f.companies.clone(),
            channel_use_cases: f.channels.clone(),
            department_use_cases: f.departments(),
            schedule_use_cases: Arc::new(
                crate::adapters::persistence::workflow::schedule_test_support::schedule_use_cases(
                    &f.persistence,
                ),
            ),
            user_use_cases: f.users.clone(),
            config: f.config.clone(),
            user_id: user.id,
            viewer: Fixture::viewer(user),
        };
        let Html(body) = channels_page(
            workspace,
            Query(WorkspaceQuery {
                company_id: Some(f.company.id),
                channel_id: Some(delegation.desk),
                new: None,
            }),
        )
        .await
        .expect("a manager opens desk settings");
        assert!(!body.contains(NO_SELECTION), "{}: a pane opens", user.email);
        assert!(
            body.contains(r#"value="managed-desk""#),
            "{}: the linked desk's own settings",
            user.email
        );
    }
}
