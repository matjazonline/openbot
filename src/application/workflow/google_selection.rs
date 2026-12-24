//! The user's explicit choice, carried outside authored workflow inputs.
use crate::domain::{
    integrations::AppPolicyDigest,
    workflow::{ExecutionId, RunId},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GoogleSelection {
    Search {
        accepted_policy_digest: AppPolicyDigest,
        binding_digest: AppPolicyDigest,
    },
    Page {
        run_id: RunId,
        execution_id: ExecutionId,
        accepted_policy_digest: AppPolicyDigest,
        binding_digest: AppPolicyDigest,
    },
    SearchResult {
        run_id: RunId,
        execution_id: ExecutionId,
        accepted_policy_digest: AppPolicyDigest,
        binding_digest: AppPolicyDigest,
    },
    Thread {
        run_id: RunId,
        execution_id: ExecutionId,
        accepted_policy_digest: AppPolicyDigest,
        binding_digest: AppPolicyDigest,
    },
    Direct {
        accepted_policy_digest: AppPolicyDigest,
        binding_digest: AppPolicyDigest,
    },
}

impl GoogleSelection {
    pub(crate) fn predecessor(&self) -> Option<(RunId, ExecutionId)> {
        match *self {
            Self::Page {
                run_id,
                execution_id,
                ..
            }
            | Self::SearchResult {
                run_id,
                execution_id,
                ..
            }
            | Self::Thread {
                run_id,
                execution_id,
                ..
            } => Some((run_id, execution_id)),
            Self::Search { .. } | Self::Direct { .. } => None,
        }
    }

    pub(crate) fn digests(&self) -> (&AppPolicyDigest, &AppPolicyDigest) {
        match self {
            Self::Page {
                accepted_policy_digest,
                binding_digest,
                ..
            }
            | Self::SearchResult {
                accepted_policy_digest,
                binding_digest,
                ..
            }
            | Self::Thread {
                accepted_policy_digest,
                binding_digest,
                ..
            }
            | Self::Search {
                accepted_policy_digest,
                binding_digest,
            }
            | Self::Direct {
                accepted_policy_digest,
                binding_digest,
            } => (accepted_policy_digest, binding_digest),
        }
    }
}
