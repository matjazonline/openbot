//! How many workflow jobs may run at once, across the database and per company. Deployment
//! operators change the limits; every claim reads them under the row lock the changes take. The
//! other per-company limits ([`WorkLimits`]) are stored and changed together with them.
use super::work_limits::{OwnWorkLimits, WorkLimits};
use crate::application::app_error::{AppError, AppResult};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// The most jobs the total limit can allow.
pub const MAX_TOTAL_JOBS: u16 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkflowCapacityPolicy {
    global: u16,
    company: u16,
}

impl WorkflowCapacityPolicy {
    pub fn new(global: u16, company: u16) -> AppResult<Self> {
        if !(2..=MAX_TOTAL_JOBS).contains(&global) {
            return Err(AppError::BadRequest(format!(
                "The total must be between 2 and {MAX_TOTAL_JOBS} jobs"
            )));
        }
        // Leave capacity for another company even when one tenant is saturated.
        if company == 0 || company >= global {
            return Err(AppError::BadRequest(format!(
                "The limit per company must be at least 1 and below the total of {global}"
            )));
        }
        Ok(Self { global, company })
    }

    pub fn global(self) -> u16 {
        self.global
    }

    pub fn company(self) -> u16 {
        self.company
    }

    /// Whether an operator may give one company this limit now.
    pub fn accepts_company_limit(self, limit: u16) -> AppResult<()> {
        if limit == 0 || limit >= self.global {
            return Err(AppError::BadRequest(format!(
                "A company's limit must be at least 1 and below the total of {}",
                self.global
            )));
        }
        Ok(())
    }

    /// The limit a claim applies to a company: its own, or the default. A total lowered after a
    /// company's limit was set still leaves room for another company.
    pub fn company_limit(self, own: Option<u16>) -> u16 {
        own.map_or(self.company, |limit| limit.min(self.global - 1))
    }
}

impl Default for WorkflowCapacityPolicy {
    fn default() -> Self {
        Self {
            global: 16,
            company: 2,
        }
    }
}

/// The policy as stored, with what a change must name to replace it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledCapacity {
    pub policy: WorkflowCapacityPolicy,
    /// What each company may hold besides jobs, unless it has its own limit.
    pub work: WorkLimits,
    pub revision: i64,
    /// `None` while the limits are still the defaults nobody changed.
    pub changed: Option<LimitChange>,
}

/// Who last changed a limit, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitChange {
    /// `None` when that account no longer exists.
    pub by: Option<String>,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy)]
pub struct PolicyWrite {
    pub actor: Uuid,
    pub policy: WorkflowCapacityPolicy,
    pub work: WorkLimits,
    /// The revision the operator was looking at; any other is a conflict.
    pub expected_revision: i64,
}

/// One company's own limits; `None` follows the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompanyLimits {
    pub jobs: Option<u16>,
    pub work: OwnWorkLimits,
}

impl CompanyLimits {
    pub const NONE: Self = Self {
        jobs: None,
        work: OwnWorkLimits::NONE,
    };
}

/// A company's own limits as stored. Revision 0 is a company no operator has set one for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstalledCompanyLimits {
    pub limits: CompanyLimits,
    pub revision: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct CompanyLimitWrite {
    pub actor: Uuid,
    pub company: Uuid,
    pub limits: CompanyLimits,
    pub expected_revision: i64,
}

/// Limits apply to the next claim. A job already running when its limit drops keeps its lease and
/// finishes; nothing new starts until the count is below the limit again.
#[async_trait]
pub trait WorkflowCapacity: Send + Sync {
    async fn capacity(&self) -> AppResult<InstalledCapacity>;
    async fn company_limits(&self, company: Uuid) -> AppResult<InstalledCompanyLimits>;
    async fn write_policy(&self, write: PolicyWrite) -> AppResult<()>;
    async fn write_company_limits(&self, write: CompanyLimitWrite) -> AppResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_company_limit_always_leaves_room_for_another_company() {
        let policy = WorkflowCapacityPolicy::new(4, 2).unwrap();
        assert_eq!(policy.company_limit(None), 2);
        assert_eq!(policy.company_limit(Some(1)), 1);
        assert_eq!(policy.company_limit(Some(3)), 3);
        assert_eq!(policy.company_limit(Some(900)), 3);
        assert!(policy.accepts_company_limit(3).is_ok());
        assert!(policy.accepts_company_limit(4).is_err());
        assert!(policy.accepts_company_limit(0).is_err());
    }
}
