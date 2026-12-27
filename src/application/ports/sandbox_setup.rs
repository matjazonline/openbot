//! Company setup commands. Only the clone and manifest commands have an interactive surface.
use async_trait::async_trait;
use chrono::Duration;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    app_error::AppResult,
    application::workflow::{IdempotencyKey, WorkflowActor},
    domain::workflow::CompanyId,
    entities::{department::DepartmentId, transport::PrincipalId},
};

pub struct CloneCompanySetup {
    pub source: CompanyId,
    pub root: DepartmentId,
    pub actor: WorkflowActor,
    pub key: IdempotencyKey,
    pub label: String,
    pub ttl: Duration,
    pub knowledge: Vec<Uuid>,
}

/// Explicit synthetic input supplied by the internal setup service.
pub struct DeclareSandboxMemorySeed {
    pub source: CompanyId,
    pub sandbox: CompanyId,
    pub actor: WorkflowActor,
    pub unit: DepartmentId,
    pub key: IdempotencyKey,
    pub level: crate::entities::access_level::AccessLevel,
    pub exposed_level: crate::entities::access_level::AccessLevel,
    pub items: Vec<crate::application::memory::MemoryDetail>,
}

pub struct FreezeSandboxSetup {
    pub source: CompanyId,
    pub sandbox: CompanyId,
    pub actor: WorkflowActor,
}

/// The eval runner supplies this input through its internal port. Runtime control issuance is
/// separate and requires the resulting attempt's exact company and bound eval run.
pub struct InstantiateAttemptSetup {
    pub source: CompanyId,
    pub actor: WorkflowActor,
    pub eval_run: Uuid,
    pub snapshot_digest: String,
    pub label: String,
    pub ttl: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupClass {
    Promotable,
    CloneOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupObject {
    pub kind: String,
    pub logical_name: String,
    pub class: SetupClass,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupStandIn {
    pub source_principal: PrincipalId,
    pub local_principal: PrincipalId,
    pub local_address: String,
    pub label: String,
    pub source_root_owner: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupLoss {
    pub object: String,
    pub reason: String,
    pub unfaithful: bool,
    pub count: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneManifest {
    pub objects: Vec<SetupObject>,
    pub standins: Vec<SetupStandIn>,
    pub omissions: Vec<SetupLoss>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxSetupResult {
    pub company: CompanyId,
    pub base_blueprint_digest: String,
    pub manifest: CloneManifest,
    pub replayed: bool,
}

#[async_trait]
pub trait SandboxSetup: Send + Sync {
    async fn can_clone(
        &self,
        source: CompanyId,
        root: DepartmentId,
        actor: WorkflowActor,
    ) -> AppResult<bool>;

    async fn clone_setup(&self, command: CloneCompanySetup) -> AppResult<SandboxSetupResult>;

    async fn manifest(
        &self,
        source: CompanyId,
        sandbox: CompanyId,
        actor: WorkflowActor,
    ) -> AppResult<SandboxSetupResult>;

    async fn declare_memory_seed(&self, command: DeclareSandboxMemorySeed) -> AppResult<String>;

    async fn freeze(&self, command: FreezeSandboxSetup) -> AppResult<String>;

    async fn instantiate(&self, command: InstantiateAttemptSetup) -> AppResult<SandboxSetupResult>;
}
