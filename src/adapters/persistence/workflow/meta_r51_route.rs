use super::meta_financial_http::Purpose;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Lane {
    Audience,
    Shop,
    Marketing,
    Profit,
}

impl Lane {
    pub(super) const fn index(self) -> usize {
        self as usize
    }

    pub(super) fn data(name: &str) -> Self {
        match name {
            "shop" => Self::Shop,
            "marketing" => Self::Marketing,
            "profit" => Self::Profit,
            _ => panic!("unexpected data lane {name}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Stage {
    Setup,
    Admit,
    InitialDrive,
    Resume,
    ModelReady,
    PreviewReady,
    FileCommitted,
    ViewsVerified,
    DenialsVerified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Step {
    name: &'static str,
    parent: Option<(&'static str, i32)>,
    wait_ordinal: Option<i32>,
}

impl Step {
    fn root(name: &'static str) -> Self {
        Self {
            name,
            parent: None,
            wait_ordinal: None,
        }
    }

    fn child(name: &'static str, parent: &'static str, ordinal: i32) -> Self {
        Self {
            name,
            parent: Some((parent, ordinal)),
            wait_ordinal: None,
        }
    }

    pub(super) fn matches(
        self,
        name: &str,
        parent: Option<(&str, i32)>,
        wait: Option<i32>,
    ) -> bool {
        self.matches_name(name) && self.parent == parent && self.wait_ordinal == wait
    }

    pub(super) fn matches_name(self, name: &str) -> bool {
        name == self.name || self.name == "rank" && matches!(name, "rank_1" | "rank_2" | "rank_3")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    Setup(Lane),
    Request {
        denied: bool,
    },
    Local(Step),
    Joint(Step, Lane),
    Model(Step),
    Returned(Step),
    Settled(Step, u8),
    Guard,
    NamedView(Purpose, Purpose),
    View {
        before: Purpose,
        after: Purpose,
        denied: bool,
    },
}

impl Kind {
    pub(super) fn step(self) -> Option<Step> {
        match self {
            Self::Local(step)
            | Self::Joint(step, _)
            | Self::Model(step)
            | Self::Returned(step)
            | Self::Settled(step, _) => Some(step),
            _ => None,
        }
    }

    pub(super) fn demand(self) -> [u8; 4] {
        let mut demand = [0; 4];
        demand[0] = match self {
            Self::Setup(Lane::Audience)
            | Self::Local(_)
            | Self::Returned(_)
            | Self::Guard
            | Self::View { .. } => 1,
            Self::Request { .. } | Self::NamedView(..) => 2,
            Self::Joint(_, lane) => {
                demand[lane.index()] = 1;
                2
            }
            Self::Model(_) => 4,
            Self::Settled(_, count) => count,
            Self::Setup(lane) => {
                demand[lane.index()] = 1;
                0
            }
        };
        demand
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Route {
    hooks: bool,
    shop: bool,
    profit: bool,
    report: bool,
}

impl Route {
    pub(super) fn named(name: &str) -> Self {
        Self {
            hooks: name.ends_with("-hooks"),
            shop: name.ends_with("-shop"),
            profit: name.starts_with("w1-profit"),
            report: matches!(name, "w1-report" | "w1-profit" | "w1-profit-hooks"),
        }
    }

    pub(super) fn groups(self, stage: Stage) -> Vec<Kind> {
        use Kind::*;
        use Lane::*;
        use Purpose::*;
        match stage {
            Stage::Setup => {
                let mut groups = vec![Setup(Audience), Setup(Shop), Setup(Marketing)];
                if self.profit {
                    groups.push(Setup(Profit));
                }
                groups
            }
            Stage::Admit | Stage::Resume => vec![Request { denied: false }],
            Stage::InitialDrive => self.initial_drive(),
            Stage::ModelReady => self.to_model(),
            Stage::PreviewReady => {
                let model = Step::root("model");
                vec![Model(model), Returned(model), Settled(model, 4)]
            }
            Stage::FileCommitted => {
                let mut groups = Vec::new();
                action(&mut groups, Step::root("preview"), Marketing);
                groups.push(Local(Step::root("preview_ok")));
                action(&mut groups, Step::root("file"), Marketing);
                groups.push(Local(Step::root("created")));
                groups
            }
            Stage::ViewsVerified => vec![
                Guard,
                NamedView(VisibilityBefore, VisibilityAfter),
                NamedView(StepBefore, StepAfter),
                NamedView(HistoryBefore, HistoryAfter),
            ],
            Stage::DenialsVerified => vec![
                View {
                    before: VisibilityBefore,
                    after: VisibilityAfter,
                    denied: true,
                },
                View {
                    before: StepBefore,
                    after: StepAfter,
                    denied: true,
                },
                View {
                    before: HistoryBefore,
                    after: HistoryAfter,
                    denied: true,
                },
                Guard,
                Request { denied: true },
            ],
        }
    }

    pub(super) fn placement_limits(self) -> Option<(usize, i64)> {
        match (self.hooks, self.shop, self.profit) {
            (true, false, false) => Some((84, 138)),
            (true, false, true) => Some((92, 152)),
            (false, true, _) => Some((96, 159)),
            _ => None,
        }
    }

    fn initial_drive(self) -> Vec<Kind> {
        assert!(self.hooks || self.shop);
        let mut groups = Vec::new();
        shopper(&mut groups, if self.shop { 8 } else { 3 });
        if self.hooks {
            matched_listing(&mut groups, "confirm");
            repeat(&mut groups, "existing", 4, false);
        }
        groups.push(Kind::Local(Step::root(if self.hooks {
            "hooks_partial"
        } else {
            "shop_partial"
        })));
        groups
    }

    fn to_model(self) -> Vec<Kind> {
        let mut groups = Vec::new();
        if self.hooks {
            action(&mut groups, Step::root("shop"), Lane::Shop);
            groups.push(Kind::Local(Step::root("match_shop")));
            matched_listing(&mut groups, "confirm_resume");
        } else {
            shopper(&mut groups, 3);
            matched_listing(&mut groups, "confirm");
        }
        repeat(&mut groups, "existing", 1, self.hooks);
        groups.push(Kind::Local(Step::root("hook_progress")));
        action(&mut groups, Step::root("winners"), Lane::Marketing);
        groups.push(Kind::Local(Step::root("winner_evidence")));
        if self.report {
            if self.profit {
                action(&mut groups, Step::root("rank"), Lane::Profit);
                groups.push(Kind::Local(Step::root("ranked_winner")));
                groups.push(Kind::Local(Step::root("rank_eligible")));
            }
            action(&mut groups, Step::root("performance"), Lane::Marketing);
        }
        groups
    }
}

fn action(groups: &mut Vec<Kind>, step: Step, lane: Lane) {
    groups.extend([
        Kind::Joint(step, lane),
        Kind::Returned(step),
        Kind::Settled(step, 3),
    ]);
}

fn repeat(groups: &mut Vec<Kind>, parent: &'static str, rounds: i32, initial_cursor: bool) {
    groups.push(Kind::Local(Step::root(parent)));
    for ordinal in 1..=rounds {
        let in_child = |name| Step::child(name, parent, ordinal);
        if parent == "existing" {
            let resumed = initial_cursor || ordinal > 1;
            groups.push(Kind::Local(in_child("cursor")));
            action(
                groups,
                in_child(if resumed { "resume" } else { "page" }),
                Lane::Marketing,
            );
            groups.push(Kind::Local(in_child(if resumed {
                "rest"
            } else {
                "project"
            })));
        } else {
            action(groups, in_child("page"), Lane::Shop);
            groups.push(Kind::Local(in_child("project")));
        }
        groups.push(Kind::Local(Step {
            wait_ordinal: Some(ordinal),
            ..Step::root(parent)
        }));
    }
}

fn shopper(groups: &mut Vec<Kind>, rounds: i32) {
    action(groups, Step::root("shop"), Lane::Shop);
    groups.push(Kind::Local(Step::root("match_shop")));
    repeat(groups, "scan", rounds, false);
}

fn matched_listing(groups: &mut Vec<Kind>, step: &'static str) {
    if step == "confirm" {
        groups.push(Kind::Local(Step::root("qualify")));
    }
    action(groups, Step::root(step), Lane::Shop);
    groups.push(Kind::Local(Step::root("check_listing")));
}

#[test]
fn meta_r51_route_preregisters_upper_seats_and_physical_placements() {
    for (name, charges, physical, held, logical) in [
        ("w1-hooks", [207, 8, 9, 0], 84, 138, 156),
        ("w1-shop", [228, 15, 5, 0], 96, 159, 168),
        ("w1-profit-hooks", [221, 8, 10, 2], 92, 152, 165),
        ("w1-profit-shop", [228, 15, 5, 1], 96, 159, 169),
    ] {
        let route = Route::named(name);
        let mut totals = [0; 4];
        let (mut rows, mut placements, mut groups) = (0, 0, 0);
        for stage in [
            Stage::Setup,
            Stage::Admit,
            Stage::InitialDrive,
            Stage::Resume,
            Stage::ModelReady,
            Stage::PreviewReady,
            Stage::FileCommitted,
            Stage::ViewsVerified,
            Stage::DenialsVerified,
        ] {
            for kind in route.groups(stage) {
                let mut demand = kind.demand().map(u16::from);
                groups += 1;
                match kind {
                    Kind::Local(_) | Kind::Model(_) | Kind::Settled(..) | Kind::Request { .. } => {
                        rows += 1;
                        placements += demand.iter().sum::<u16>();
                        if matches!(kind, Kind::Request { denied: true }) {
                            demand[0] = 1;
                        }
                    }
                    Kind::Joint(..) => {
                        rows += 2;
                        placements += demand.iter().sum::<u16>();
                    }
                    // Reconstruct the frozen R51 ceilings before the R53 view replacement.
                    Kind::NamedView(..) => {
                        demand[0] = 21;
                        groups += 20;
                    }
                    _ => {}
                }
                for (used, extra) in totals.iter_mut().zip(demand) {
                    *used += extra;
                }
            }
        }
        assert_eq!(
            (totals, rows, placements, groups),
            (charges, physical, held, logical),
            "{name}"
        );
    }
}
