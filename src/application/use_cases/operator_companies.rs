//! The deployment operator's view of every company: what each is running, how many workflow jobs
//! may run at once in total and per company, and what else one company may hold at once.

use std::sync::Arc;
use tracing::info;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::{
        company_load::{
            CompanyActivity, CompanyLoad, CompanyLoadQuery, CompanyLoadReader, DeploymentLoad,
            OpenRun,
        },
        workflow::{
            capacity::{
                CompanyLimitWrite, CompanyLimits, InstalledCapacity, InstalledCompanyLimits,
                PolicyWrite, WorkflowCapacity, WorkflowCapacityPolicy,
            },
            work_limits::WorkLimits,
        },
    },
    entities::user::Caller,
    use_cases::caller::require_operator,
};

pub const COMPANIES_PER_PAGE: i64 = 50;
/// The last page the list offers. A search reaches any company past it.
pub const MAX_COMPANY_PAGE: i64 = 200;
pub const MAX_COMPANY_SEARCH: usize = 100;

/// Which companies to list, as an operator asked for them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompanySearch {
    pub text: Option<String>,
    /// Counted from zero.
    pub page: i64,
}

impl CompanySearch {
    pub fn new(text: Option<&str>, page: Option<i64>) -> AppResult<Self> {
        let text = text.map(str::trim).filter(|text| !text.is_empty());
        if text.is_some_and(|text| text.chars().count() > MAX_COMPANY_SEARCH) {
            return Err(AppError::BadRequest(format!(
                "A search is at most {MAX_COMPANY_SEARCH} characters"
            )));
        }
        let page = page.unwrap_or(0);
        if !(0..=MAX_COMPANY_PAGE).contains(&page) {
            return Err(AppError::BadRequest("No such page of companies".into()));
        }
        Ok(Self {
            text: text.map(str::to_owned),
            page,
        })
    }
}

#[derive(Debug, Clone)]
pub struct CompaniesOverview {
    pub capacity: InstalledCapacity,
    pub load: DeploymentLoad,
    pub companies: Vec<CompanyLoad>,
    pub more: bool,
}

/// One company's current work, cheap enough to refresh while it is open.
#[derive(Debug, Clone)]
pub struct CompanyWork {
    pub capacity: InstalledCapacity,
    pub own: InstalledCompanyLimits,
    pub load: CompanyLoad,
    pub runs: Vec<OpenRun>,
}

/// Every method is the operator's alone: anyone else is told there is nothing here.
pub struct OperatorCompanyUseCases {
    capacity: Arc<dyn WorkflowCapacity>,
    loads: Arc<dyn CompanyLoadReader>,
}

impl OperatorCompanyUseCases {
    pub fn new(capacity: Arc<dyn WorkflowCapacity>, loads: Arc<dyn CompanyLoadReader>) -> Self {
        Self { capacity, loads }
    }

    /// For a transport that must refuse before it validates what was sent. Every method repeats
    /// the check.
    pub fn authorize(&self, caller: &Caller) -> AppResult<()> {
        require_operator(caller)
    }

    pub async fn overview(
        &self,
        caller: &Caller,
        search: &CompanySearch,
    ) -> AppResult<CompaniesOverview> {
        require_operator(caller)?;
        let mut companies = self
            .loads
            .company_loads(CompanyLoadQuery {
                search: search.text.clone(),
                limit: COMPANIES_PER_PAGE + 1,
                offset: search.page * COMPANIES_PER_PAGE,
            })
            .await?;
        let more = companies.len() as i64 > COMPANIES_PER_PAGE;
        companies.truncate(COMPANIES_PER_PAGE as usize);
        Ok(CompaniesOverview {
            capacity: self.capacity.capacity().await?,
            load: self.loads.deployment_load().await?,
            companies,
            more,
        })
    }

    pub async fn company_work(&self, caller: &Caller, company: Uuid) -> AppResult<CompanyWork> {
        require_operator(caller)?;
        let load = self
            .loads
            .company_load(company)
            .await?
            .ok_or_else(|| AppError::NotFound("Company not found".into()))?;
        Ok(CompanyWork {
            capacity: self.capacity.capacity().await?,
            own: self.capacity.company_limits(company).await?,
            load,
            runs: self.loads.open_runs(company).await?,
        })
    }

    pub async fn company_activity(
        &self,
        caller: &Caller,
        company: Uuid,
    ) -> AppResult<CompanyActivity> {
        require_operator(caller)?;
        self.loads.company_activity(company).await
    }

    pub async fn set_limits(
        &self,
        caller: &Caller,
        policy: WorkflowCapacityPolicy,
        work: WorkLimits,
        expected_revision: i64,
    ) -> AppResult<()> {
        require_operator(caller)?;
        self.capacity
            .write_policy(PolicyWrite {
                actor: caller.user_id,
                policy,
                work,
                expected_revision,
            })
            .await?;
        info!(operator_id = %caller.user_id, total = policy.global(),
            per_company = policy.company(), ?work, "Company limits changed");
        Ok(())
    }

    pub async fn set_company_limits(
        &self,
        caller: &Caller,
        company: Uuid,
        limits: CompanyLimits,
        expected_revision: i64,
    ) -> AppResult<()> {
        require_operator(caller)?;
        self.capacity
            .write_company_limits(CompanyLimitWrite {
                actor: caller.user_id,
                company,
                limits,
                expected_revision,
            })
            .await?;
        info!(operator_id = %caller.user_id, company_id = %company, ?limits,
            "One company's limits changed");
        Ok(())
    }
}
