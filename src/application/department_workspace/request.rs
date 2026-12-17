use super::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CompletionWindow {
    #[default]
    Today,
    Week,
    Month,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DepartmentView {
    #[default]
    Map,
    Directory,
    Building,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DepartmentSort {
    #[default]
    Default,
    Name,
    Attention,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DepartmentTab {
    #[default]
    Overview,
    Work,
    Members,
    Desks,
    Activity,
    Learning,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkFilter {
    #[default]
    Open,
    Running,
    Waiting,
    Queued,
    Succeeded,
    Failed,
    Cancelled,
    Attention,
}

macro_rules! parse_choice {
    ($name:ident, {$($variant:ident => $value:literal),+}) => {
        impl $name {
            pub const fn as_str(self) -> &'static str { match self { $(Self::$variant => $value),+ } }
            pub fn parse(value: &str) -> AppResult<Self> { match value {
                $($value => Ok(Self::$variant)),+,
                _ => Err(AppError::BadRequest(format!("Invalid {} selection", stringify!($name)))),
            } }
        }
    };
}
parse_choice!(CompletionWindow, { Today => "today", Week => "week", Month => "month" });
parse_choice!(DepartmentView, { Map => "map", Directory => "directory", Building => "building" });
parse_choice!(DepartmentSort, { Default => "default", Name => "name", Attention => "attention" });
parse_choice!(DepartmentTab, { Overview => "overview", Work => "work", Members => "members", Desks => "desks", Activity => "activity", Learning => "learning" });
parse_choice!(WorkFilter, { Open => "open", Running => "running", Waiting => "waiting", Queued => "queued", Succeeded => "succeeded", Failed => "failed", Cancelled => "cancelled", Attention => "attention" });

#[derive(Debug, Clone)]
pub struct PageInput {
    cursor: Option<WorkspaceCursor>,
    limit: usize,
}
impl Default for PageInput {
    fn default() -> Self {
        Self {
            cursor: None,
            limit: Self::DEFAULT_LIMIT,
        }
    }
}
impl PageInput {
    pub const DEFAULT_LIMIT: usize = 50;
    pub const MAX_LIMIT: usize = 100;

    /// The first page of a bounded preview.
    pub fn first(limit: usize) -> Self {
        Self {
            cursor: None,
            limit,
        }
    }

    pub fn token(&self) -> Option<String> {
        self.cursor.as_ref().map(WorkspaceCursor::token)
    }
    pub fn new(cursor: Option<&str>, limit: usize) -> AppResult<Self> {
        if !(1..=Self::MAX_LIMIT).contains(&limit) {
            return Err(AppError::BadRequest(format!(
                "Use 1–{} rows per page.",
                Self::MAX_LIMIT
            )));
        }
        Ok(Self {
            cursor: cursor.map(WorkspaceCursor::parse).transpose()?,
            limit,
        })
    }
    pub fn limit(&self) -> usize {
        self.limit
    }
    pub fn position(&self, scope: &str) -> AppResult<Option<&CursorPosition>> {
        self.cursor
            .as_ref()
            .map(|cursor| cursor.position(scope))
            .transpose()
    }
}

#[derive(Debug, Clone, Default)]
pub struct WorkspaceRequest {
    pub view: DepartmentView,
    pub sort: DepartmentSort,
    pub window: CompletionWindow,
    pub tab: DepartmentTab,
    pub filter: WorkFilter,
    pub q: String,
    pub page: PageInput,
    pub selected: Option<DepartmentId>,
    pub branch: Option<DepartmentId>,
    pub floor: Option<usize>,
}
