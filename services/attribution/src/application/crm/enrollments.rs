//! Campaign stage lists, variant assignment and the forward-only stage rule.
//! Pure; the adapter applies these decisions under the enrollment row lock.
use super::{
    Result, invalid,
    profiles::{ProfileId, token},
};
use crate::application::{ids::entity_id, setup::StoreId};
use serde::Deserialize;
use std::collections::BTreeSet;
use uuid::Uuid;

entity_id!(EnrollmentId);

pub const MAX_STAGES: usize = 32;
/// The implicit final stage of every campaign: set by a do-not-contact entry or by hand.
pub const STOPPED: &str = "stopped";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageList {
    pub stages: Vec<String>,
    #[serde(default)]
    pub final_stages: Vec<String>,
}

impl StageList {
    /// Validates tokens, distinctness, the bound, the reserved `stopped` and the
    /// final subset. Final stages are returned in list order.
    pub fn normalize(self) -> Result<Self> {
        if self.stages.len() > MAX_STAGES {
            return Err(invalid("stages_invalid"));
        }
        let mut seen = BTreeSet::new();
        for stage in &self.stages {
            if stage == STOPPED {
                return Err(invalid("stage_reserved"));
            }
            if !token(stage, 64) || !seen.insert(stage.as_str()) {
                return Err(invalid("stages_invalid"));
            }
        }
        let finals: BTreeSet<&str> = self.final_stages.iter().map(String::as_str).collect();
        if finals.contains(STOPPED) {
            return Err(invalid("stage_reserved"));
        }
        if finals.len() != self.final_stages.len() || !finals.is_subset(&seen) {
            return Err(invalid("stages_invalid"));
        }
        let final_stages = self
            .stages
            .iter()
            .filter(|s| finals.contains(s.as_str()))
            .cloned()
            .collect();
        Ok(Self {
            stages: self.stages,
            final_stages,
        })
    }
}

/// `PUT /v1/campaigns/{id}/stages`: a whole replacement guarded by the stage-list revision.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagesWrite {
    pub revision: i64,
    pub stages: Vec<String>,
    #[serde(default)]
    pub final_stages: Vec<String>,
}
impl StagesWrite {
    pub fn normalize(self) -> Result<(i64, StageList)> {
        if self.revision < 1 {
            return Err(invalid("revision_invalid"));
        }
        let list = StageList {
            stages: self.stages,
            final_stages: self.final_stages,
        }
        .normalize()?;
        Ok((self.revision, list))
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentWrite {
    #[serde(default)]
    pub store_id: Option<StoreId>,
    pub campaign_id: Uuid,
    pub profile_id: ProfileId,
    #[serde(default)]
    pub ad_id: Option<Uuid>,
    #[serde(default)]
    pub assign_variant: bool,
}
impl EnrollmentWrite {
    pub fn variant(&self) -> Result<Variant> {
        match (self.ad_id, self.assign_variant) {
            (Some(_), true) => Err(invalid("variant_invalid")),
            (Some(ad), false) => Ok(Variant::Named(ad)),
            (None, true) => Ok(Variant::Assign),
            (None, false) => Ok(Variant::None),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    None,
    Named(Uuid),
    Assign,
}

/// `PATCH /v1/enrollments/{id}`: `stage` is required and may be null.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentUpdate {
    pub revision: i64,
    #[serde(deserialize_with = "nullable")]
    pub stage: Option<Option<String>>,
}
impl EnrollmentUpdate {
    /// The requested stage (`None` = no stage). Membership in the campaign's list is
    /// checked by the adapter against the locked campaign row.
    pub fn normalize(self) -> Result<(i64, Option<String>)> {
        let stage = self.stage.ok_or(invalid("stage_invalid"))?;
        if stage.as_deref().is_some_and(|s| !token(s, 64)) {
            return Err(invalid("stage_invalid"));
        }
        Ok((self.revision, stage))
    }
}
fn nullable<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// Uniform index into `len` candidates from 128 random bits; `None` without candidates.
/// The modulo bias is at most `len / 2^128`.
pub fn pick(len: usize, random: u128) -> Option<usize> {
    (len > 0).then(|| (random % len as u128) as usize)
}

/// Whether an enrollment's current stage is final: `stopped`, or listed as final now.
pub fn is_final(current: Option<&str>, final_stages: &[String]) -> bool {
    current.is_some_and(|c| c == STOPPED || final_stages.iter().any(|f| f == c))
}

/// The forward-only rule for an activity carrying `next`. `next` must be in `stages`
/// (otherwise the activity has no stage effect and this is not called). A current
/// stage that is no longer listed counts as position 0, so any listed stage is forward.
pub fn advances(
    stages: &[String],
    final_stages: &[String],
    current: Option<&str>,
    next: &str,
) -> bool {
    let position = |s: &str| stages.iter().position(|x| x == s).map(|p| p + 1);
    let Some(to) = position(next) else {
        return false;
    };
    if is_final(current, final_stages) {
        return false;
    }
    current.is_none_or(|c| to > position(c).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(stages: &[&str], finals: &[&str]) -> Result<StageList> {
        StageList {
            stages: stages.iter().map(|s| s.to_string()).collect(),
            final_stages: finals.iter().map(|s| s.to_string()).collect(),
        }
        .normalize()
    }
    fn code(r: Result<StageList>) -> &'static str {
        match r {
            Err(super::super::Error::Rejected { code, .. }) => code,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn attribution_enrollments_stage_lists_are_validated() {
        let ok = list(&["contacted", "replied", "won", "lost"], &["lost", "won"]).unwrap();
        assert_eq!(
            ok.final_stages,
            ["won", "lost"],
            "final stages in list order"
        );
        assert!(list(&[], &[]).unwrap().stages.is_empty());
        assert_eq!(code(list(&["a", "stopped"], &[])), "stage_reserved");
        assert_eq!(code(list(&["a"], &["stopped"])), "stage_reserved");
        assert_eq!(code(list(&["a", "a"], &[])), "stages_invalid");
        assert_eq!(code(list(&["Bad"], &[])), "stages_invalid");
        assert_eq!(code(list(&["a"], &["b"])), "stages_invalid");
        assert_eq!(code(list(&["a"], &["a", "a"])), "stages_invalid");
        let many: Vec<String> = (0..33).map(|i| format!("s{i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(code(list(&many, &[])), "stages_invalid");
        assert!(list(&many[..32], &[]).is_ok());
    }

    #[test]
    fn attribution_enrollments_stage_moves_forward_only() {
        let stages: Vec<String> = ["contacted", "replied", "meeting", "won", "lost"]
            .map(String::from)
            .into();
        let finals: Vec<String> = ["won", "lost"].map(String::from).into();
        assert!(advances(&stages, &finals, None, "contacted"));
        assert!(advances(&stages, &finals, Some("contacted"), "meeting"));
        assert!(
            !advances(&stages, &finals, Some("meeting"), "replied"),
            "earlier"
        );
        assert!(
            !advances(&stages, &finals, Some("meeting"), "meeting"),
            "equal"
        );
        assert!(!advances(&stages, &finals, Some("won"), "lost"), "final");
        assert!(!advances(&stages, &finals, Some(STOPPED), "won"), "stopped");
        assert!(
            advances(&stages, &finals, Some("removed"), "contacted"),
            "unlisted counts as 0"
        );
        assert!(!advances(&stages, &finals, None, "unknown"), "not in list");
        assert!(
            advances(&stages, &finals, Some("meeting"), "lost"),
            "into a final stage"
        );
        assert!(is_final(Some(STOPPED), &[]));
        assert!(!is_final(None, &finals));
    }

    /// Fixed seed (splitmix64): 6 candidates, 120,000 draws. The chi-square
    /// statistic for 5 degrees of freedom stays below 20.5 (p ≈ 0.001).
    #[test]
    fn attribution_enrollments_variant_pick_is_uniform_with_fixed_seed() {
        let mut state: u64 = 0x5eed_f7c0_0003;
        let mut next = || {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };
        let mut counts = [0u32; 6];
        let draws = 120_000;
        for _ in 0..draws {
            let r = ((next() as u128) << 64) | next() as u128;
            counts[pick(6, r).unwrap()] += 1;
        }
        let expected = draws as f64 / 6.0;
        let chi: f64 = counts
            .iter()
            .map(|&c| (c as f64 - expected).powi(2) / expected)
            .sum();
        assert!(chi < 20.5, "{counts:?} chi={chi}");
        assert_eq!(pick(0, 7), None);
        assert_eq!(pick(1, u128::MAX), Some(0));
    }
}
