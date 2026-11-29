//! Application boundary for the human-operational queue and its business report.
//!
//! [`AttentionUseCases`] decides who may read which view; the HTTP routes only translate a request
//! into it and its answer into a page.

use std::{sync::Arc, time::Instant};

use async_trait::async_trait;
use uuid::Uuid;

use crate::app_error::AppResult;
use crate::application::ports::channel::ChannelPersistence;
use crate::domain::monitoring::MonitoringService;
use crate::entities::attention::AttentionCursor;
use crate::entities::attention::AttentionPage;
use crate::entities::attention::AttentionQuery;
use crate::entities::attention::AttentionSourceKind;
use crate::entities::attention::AttentionView;
use crate::entities::attention::OperationalSummary;
use crate::entities::company::CompanyAccess;
use crate::entities::transport::PrincipalId;
use crate::entities::user::Viewer;
use crate::use_cases::channel::ChannelReaders;
use crate::use_cases::channel::readable_channels;
use crate::use_cases::company::CompanyPersistence;
use crate::use_cases::company::company_not_found;
use crate::use_cases::company::readable_company;
use crate::use_cases::participant::ParticipantPersistence;

#[async_trait]
pub trait AttentionPersistence: Send + Sync {
    async fn list_attention(&self, query: AttentionQuery<'_>) -> AppResult<AttentionPage>;

    /// Every eligible item of `query`'s view and scope that sits on a desk, counted once per desk,
    /// over the same sources as [`Self::list_attention`] and without its cursor or working set.
    /// Its one caller is [`AttentionUseCases::managed_team_work_counts`], which fixes the scope.
    async fn attention_desk_counts(&self, query: AttentionQuery<'_>)
    -> AppResult<Vec<(Uuid, u64)>>;

    /// For owners and admins: company-associated sources are included.
    async fn operational_summary(
        &self,
        company_id: uuid::Uuid,
        visible_channel_ids: &[uuid::Uuid],
        viewer: PrincipalId,
    ) -> AppResult<OperationalSummary>;
}

/// What a viewer may read in one company's queue: their access, the principal their work is
/// assigned to, and the channels they can see.
#[derive(Debug, Clone)]
pub struct AttentionReadContext {
    pub access: CompanyAccess,
    pub principal_id: PrincipalId,
    pub visible_channel_ids: Vec<Uuid>,
    /// The department each visible desk belongs to, for a one-department view.
    pub desk_departments: Vec<(Uuid, Option<crate::entities::department::DepartmentId>)>,
}

/// What a viewer may inspect in one company: their read context, the departments they manage, and
/// the readable desks of those departments — the batch form of `WorkflowOperation::Inspect` on a
/// desk (desk view access and management of the desk's department). Only
/// [`AttentionUseCases::inspection`] builds it, from current state.
#[derive(Debug, Clone)]
pub struct InspectionContext {
    context: AttentionReadContext,
    managed: std::collections::HashSet<crate::entities::department::DepartmentId>,
    inspectable: Vec<(Uuid, crate::entities::department::DepartmentId)>,
}

impl InspectionContext {
    pub fn read(&self) -> &AttentionReadContext {
        &self.context
    }

    pub fn managed(&self) -> &std::collections::HashSet<crate::entities::department::DepartmentId> {
        &self.managed
    }

    /// Each inspectable desk with its department.
    pub fn inspectable(&self) -> &[(Uuid, crate::entities::department::DepartmentId)] {
        &self.inspectable
    }

    /// The inspectable desks, of one department when it is given.
    pub fn inspectable_desks(
        &self,
        department: Option<crate::entities::department::DepartmentId>,
    ) -> Vec<Uuid> {
        self.inspectable
            .iter()
            .filter(|(_, owner)| department.is_none_or(|department| *owner == department))
            .map(|(desk, _)| *desk)
            .collect()
    }
}

/// The desks [`AttentionUseCases::managed_team_work`] reads: nothing at all for someone who manages
/// no department or not `department`.
pub(crate) fn managed_desks(
    inspection: &InspectionContext,
    department: Option<crate::entities::department::DepartmentId>,
) -> AppResult<Vec<Uuid>> {
    let manages = match department {
        Some(department) => inspection.managed.contains(&department),
        None => !inspection.managed.is_empty(),
    };
    if !manages {
        return Err(company_not_found());
    }
    Ok(inspection.inspectable_desks(department))
}

pub(crate) fn managed_query<'a>(
    inspection: &'a InspectionContext,
    desks: &'a [Uuid],
    cursor: Option<&'a AttentionCursor>,
    limit: usize,
) -> AttentionQuery<'a> {
    AttentionQuery {
        company_id: inspection.context.access.company.id,
        principal_id: inspection.context.principal_id,
        visible_channel_ids: desks,
        manager: inspection.context.access.membership.administers_company(),
        company_items: false,
        direct_items: false,
        view: AttentionView::TeamWork,
        cursor,
        limit,
    }
}

/// One page request of the queue, already parsed from the transport.
#[derive(Debug, Clone, Copy)]
pub struct AttentionListRequest<'a> {
    pub view: AttentionView,
    pub cursor: Option<&'a AttentionCursor>,
    pub limit: Option<usize>,
    /// Only this department's desks (01-departments 04C.1).
    pub department: Option<crate::entities::department::DepartmentId>,
}

/// A page of the queue together with the access it was read under, for the page shell.
#[derive(Debug, Clone)]
pub struct AttentionListing {
    pub access: CompanyAccess,
    pub page: AttentionPage,
    /// The desks the viewer can read, for naming their departments.
    pub readable_desks: Vec<Uuid>,
}

#[derive(Clone)]
pub struct AttentionUseCases {
    attention: Arc<dyn AttentionPersistence>,
    companies: Arc<dyn CompanyPersistence>,
    channels: Arc<dyn ChannelPersistence>,
    participants: Arc<dyn ParticipantPersistence>,
    monitoring: Arc<dyn MonitoringService>,
}

impl AttentionUseCases {
    pub fn new(
        attention: Arc<dyn AttentionPersistence>,
        companies: Arc<dyn CompanyPersistence>,
        channels: Arc<dyn ChannelPersistence>,
        participants: Arc<dyn ParticipantPersistence>,
        monitoring: Arc<dyn MonitoringService>,
    ) -> Self {
        Self {
            attention,
            companies,
            channels,
            participants,
            monitoring,
        }
    }

    /// The viewer's read context in one company. Someone who is nothing to the company, or who
    /// has no person principal in it, is told the company does not exist; a lookup failure is an
    /// error, never a refusal.
    pub async fn read_context(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
    ) -> AppResult<AttentionReadContext> {
        let access = readable_company(self.companies.as_ref(), viewer.user_id, company_id).await?;
        let principal_id = self
            .participants
            .access_context_for_user(company_id, viewer.user_id)
            .await?
            .and_then(|context| context.principal_id)
            .ok_or_else(crate::use_cases::company::company_not_found)?;
        let readers = ChannelReaders {
            companies: self.companies.as_ref(),
            channels: self.channels.as_ref(),
            participants: self.participants.as_ref(),
        };
        let visible = readable_channels(&readers, viewer, company_id).await?;
        Ok(AttentionReadContext {
            access,
            principal_id,
            visible_channel_ids: visible.iter().map(|channel| channel.id).collect(),
            desk_departments: visible
                .iter()
                .map(|channel| (channel.id, Some(channel.department_id)))
                .collect(),
        })
    }

    /// One page of the queue. The team view is company administration (Plan06 U4/U5): anyone
    /// else asking for it is told nothing, the same as a stranger (02A.4).
    pub async fn list(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
        request: AttentionListRequest<'_>,
    ) -> AppResult<AttentionListing> {
        let context = self.read_context(viewer, company_id).await?;
        let manager = context.access.membership.administers_company();
        if request.view == AttentionView::TeamWork && !manager {
            return Err(company_not_found());
        }
        // A one-department view reads only that department's visible desks, and no
        // company-associated items, which belong to no desk.
        let department_desks: Vec<Uuid>;
        let (visible_channel_ids, company_items) = match request.department {
            None => (context.visible_channel_ids.as_slice(), manager),
            Some(department) => {
                department_desks = context
                    .desk_departments
                    .iter()
                    .filter(|(_, owner)| *owner == Some(department))
                    .map(|(desk, _)| *desk)
                    .collect();
                (department_desks.as_slice(), false)
            }
        };
        let started = Instant::now();
        let page = self
            .attention
            .list_attention(AttentionQuery {
                company_id: context.access.company.id,
                principal_id: context.principal_id,
                visible_channel_ids,
                manager,
                company_items,
                direct_items: request.department.is_none(),
                view: request.view,
                cursor: request.cursor,
                limit: request.limit.unwrap_or(AttentionQuery::DEFAULT_LIMIT),
            })
            .await?;
        self.record_page_metrics(request.view, &page, started);
        Ok(AttentionListing {
            access: context.access,
            page,
            readable_desks: context.visible_channel_ids,
        })
    }

    /// The viewer's [`InspectionContext`] in one company. A lookup failure is an error.
    pub async fn inspection(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
    ) -> AppResult<InspectionContext> {
        let context = self.read_context(viewer, company_id).await?;
        let managed: std::collections::HashSet<_> = self
            .participants
            .managed_units(
                viewer.user_id,
                crate::domain::workflow::CompanyId::new(company_id),
            )
            .await?
            .into_iter()
            .collect();
        let inspectable = context
            .desk_departments
            .iter()
            .filter_map(|(desk, owner)| {
                owner
                    .filter(|owner| managed.contains(owner))
                    .map(|owner| (*desk, owner))
            })
            .collect();
        Ok(InspectionContext {
            context,
            managed,
            inspectable,
        })
    }

    /// The team view of the queue for whoever manages a department (ui-department D1, the user's
    /// decision of 2026-11-21): only items on the desks they may inspect, of `department` when it
    /// is given, and never company-associated or direct-address items. Owners and admins read the
    /// same scope. Someone who manages nothing, or a department they do not manage, is told
    /// nothing. A non-administrator's decisions and escalations link to their page, which opens
    /// for whoever can read the run's desk; their other items carry no link, since run, binding
    /// and delivery pages are company administration.
    pub async fn managed_team_work(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
        department: Option<crate::entities::department::DepartmentId>,
        cursor: Option<&AttentionCursor>,
        limit: usize,
    ) -> AppResult<AttentionPage> {
        let inspection = self.inspection(viewer, company_id).await?;
        let desks = managed_desks(&inspection, department)?;
        let manager = inspection.context.access.membership.administers_company();
        let started = Instant::now();
        let mut page = self
            .attention
            .list_attention(managed_query(&inspection, &desks, cursor, limit))
            .await?;
        // A decision or escalation page opens for whoever can read its run's desk, and every desk
        // here is one the manager reads (ws2 B1-F6). Run, binding and delivery pages are company
        // administration, so their items carry no link.
        if !manager {
            for item in &mut page.items {
                if !matches!(
                    item.source_kind,
                    AttentionSourceKind::Decision | AttentionSourceKind::EscalationDecision
                ) {
                    item.href = None;
                }
            }
        }
        self.record_page_metrics(AttentionView::TeamWork, &page, started);
        Ok(page)
    }

    /// [`Self::managed_team_work`]'s items counted per inspectable desk, exactly.
    pub async fn managed_team_work_counts(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
    ) -> AppResult<Vec<(Uuid, u64)>> {
        let inspection = self.inspection(viewer, company_id).await?;
        let desks = managed_desks(&inspection, None)?;
        self.attention
            .attention_desk_counts(managed_query(&inspection, &desks, None, 1))
            .await
    }

    /// The company's operational summary, for its owner and admins; anyone else is told nothing.
    pub async fn operational_summary(
        &self,
        viewer: &Viewer,
        company_id: Uuid,
    ) -> AppResult<OperationalSummary> {
        let context = self.read_context(viewer, company_id).await?;
        if !context.access.membership.administers_company() {
            return Err(company_not_found());
        }
        let started = Instant::now();
        let summary = self
            .attention
            .operational_summary(
                company_id,
                &context.visible_channel_ids,
                context.principal_id,
            )
            .await?;
        self.monitoring.record_histogram(
            "operational_summary_query_duration",
            started.elapsed().as_secs_f64() * 1_000.0,
            &[],
        );
        Ok(summary)
    }

    fn record_page_metrics(&self, view: AttentionView, page: &AttentionPage, started: Instant) {
        let labels = [("view", view_label(view))];
        self.monitoring.record_histogram(
            "attention_query_duration",
            started.elapsed().as_secs_f64() * 1_000.0,
            &labels,
        );
        self.monitoring.record_gauge(
            "attention_working_set_size",
            page.working_set_size as f64,
            &labels,
        );
        if page.truncated {
            self.monitoring
                .increment_counter("attention_working_set_truncated", 1, &labels);
        }
    }
}

const fn view_label(view: AttentionView) -> &'static str {
    match view {
        AttentionView::MyWork => "my_work",
        AttentionView::Unassigned => "unassigned",
        AttentionView::TeamWork => "team_work",
    }
}
