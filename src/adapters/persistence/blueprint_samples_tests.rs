//! `blueprint_samples_` (plan 10, 06B.4): every shipped sample parses, plans without a refusal on
//! a fresh company with one ready model, applies, and exports equal to itself.
use super::blueprint_apply::{blueprints, planned_apply, ready_model};
use super::*;
use crate::application::blueprint::samples::SAMPLES;
use crate::application::blueprint::{Encoding, parse};
use crate::use_cases::agent::SpamScanning;

#[tokio::test]
async fn blueprint_samples_plan_without_refusal_apply_and_export_as_written() {
    for sample in SAMPLES {
        let Some(f) = Departments::new().await else {
            return;
        };
        let root = f.root_id().await;
        ready_model(&f, root).await;
        let parsed = parse::parse(sample.source.as_bytes(), Encoding::Yaml)
            .unwrap_or_else(|error| panic!("{}: {error:?}", sample.id));
        let preview = blueprints(&f, SpamScanning::Available)
            .preview(
                f.owner,
                f.company,
                root,
                sample.source.as_bytes(),
                Encoding::Yaml,
            )
            .await
            .unwrap();
        assert_eq!(preview.refusals, Vec::new(), "{}", sample.id);
        planned_apply(&f, f.owner, root, sample.source, sample.id)
            .await
            .unwrap()
            .unwrap_or_else(|refusal| panic!("{}: {refusal:?}", sample.id));
        let unit: Uuid =
            sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND slug = $2")
                .bind(f.company)
                .bind(parsed.unit.slug.as_str())
                .fetch_one(f.pool())
                .await
                .unwrap();
        // Applied again, the sample plans to nothing: what it states is what was written.
        let again = blueprints(&f, SpamScanning::Available)
            .preview(
                f.owner,
                f.company,
                root,
                sample.source.as_bytes(),
                Encoding::Yaml,
            )
            .await
            .unwrap();
        assert_eq!(
            (again.refusals.len(), again.operations.len()),
            (0, 0),
            "{}: {:?}",
            sample.id,
            again.operations
        );
        let exported =
            super::blueprint_export::export(&f, f.owner, DepartmentId::new(unit), Encoding::Yaml)
                .await
                .unwrap();
        let exported = parse::parse(&exported, Encoding::Yaml).unwrap();
        // Every value the sample states is in the export of what it created.
        let stated = serde_json::to_value(&parsed.unit).unwrap();
        let written = serde_json::to_value(&exported.unit).unwrap();
        assert_stated(&stated, &written, sample.id);
    }
}

/// Every key `stated` sets is in `written` with the same value; lists match by position. The one
/// expected difference: `model: default` is written as the model it resolved to.
fn assert_stated(stated: &serde_json::Value, written: &serde_json::Value, at: &str) {
    use serde_json::Value;
    match (stated, written) {
        (Value::String(default), Value::Object(pinned))
            if at.ends_with(".model") && default == "default" =>
        {
            assert!(
                pinned.contains_key("provider") && pinned.contains_key("model"),
                "{at}"
            );
        }
        (Value::Object(stated), Value::Object(written)) => {
            for (key, value) in stated {
                let path = format!("{at}.{key}");
                let found = written
                    .get(key)
                    .unwrap_or_else(|| panic!("{path} is not in the export: {written:?}"));
                assert_stated(value, found, &path);
            }
        }
        (Value::Array(stated), Value::Array(written)) => {
            assert_eq!(stated.len(), written.len(), "{at}");
            for (index, (stated, written)) in stated.iter().zip(written).enumerate() {
                assert_stated(stated, written, &format!("{at}[{index}]"));
            }
        }
        _ => assert_eq!(stated, written, "{at}"),
    }
}
