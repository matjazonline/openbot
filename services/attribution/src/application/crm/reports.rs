//! Activity analytics and campaign flow queries (plan 05B). Pure validation; the
//! report conventions follow REPORTING.md: a half-open RFC3339 interval of at most
//! 93 days, an IANA time zone, and rejection of unknown or duplicated fields.
use super::{
    Result,
    activities::{Direction, channel, type_name},
    invalid,
};
use crate::application::{setup::StoreId, website::parse_time};
use chrono::{DateTime, Duration, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAX_DAYS: i64 = 93;
pub const MAX_FUNNEL_STEPS: usize = 8;
pub const MAX_PAGE: u16 = 100;
pub const MAX_CURSOR: usize = 512;
pub const MAX_EXPORT_ROWS: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grouping {
    Day,
    Type,
    Channel,
    Campaign,
    Variant,
}
impl Grouping {
    pub fn as_str(self) -> &'static str {
        match self {
            Grouping::Day => "day",
            Grouping::Type => "type",
            Grouping::Channel => "channel",
            Grouping::Campaign => "campaign",
            Grouping::Variant => "variant",
        }
    }
}

/// The interval every report shares.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Interval {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub timezone: String,
}
pub fn interval(start: &str, end: &str, timezone: &str) -> Result<Interval> {
    let start = parse_time(start).map_err(|_| invalid("interval_invalid"))?;
    let end = parse_time(end).map_err(|_| invalid("interval_invalid"))?;
    if start >= end || end - start > Duration::days(MAX_DAYS) {
        return Err(invalid("interval_invalid"));
    }
    if timezone.len() > 64 {
        return Err(invalid("timezone_invalid"));
    }
    let zone = timezone
        .parse::<Tz>()
        .map_err(|_| invalid("timezone_invalid"))?;
    Ok(Interval {
        start,
        end,
        timezone: zone.name().into(),
    })
}

/// `GET /v1/activity-analytics` and `/export`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsQuery {
    pub start: String,
    pub end: String,
    pub timezone: String,
    pub store_id: Option<StoreId>,
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    pub channel: Option<String>,
    pub direction: Option<Direction>,
    pub campaign_id: Option<Uuid>,
    pub ad_id: Option<Uuid>,
    pub segment_id: Option<Uuid>,
    pub group_by: Option<Grouping>,
    pub rate_numerator: Option<String>,
    pub rate_denominator: Option<String>,
    /// 2–8 comma-separated type names, in order.
    pub funnel: Option<String>,
    pub limit: Option<u16>,
    pub cursor: Option<String>,
}

/// A period rate's types: distinct profiles with the numerator type over distinct
/// profiles with the denominator type, in the same group and interval.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RateTypes {
    pub numerator: String,
    pub denominator: String,
}

/// A validated analytics request. `store_id` is resolved by the adapter.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Analytics {
    #[serde(flatten)]
    pub interval: Interval,
    #[serde(skip)]
    pub store_id: Option<StoreId>,
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    pub channel: Option<String>,
    pub direction: Option<Direction>,
    pub campaign_id: Option<Uuid>,
    pub ad_id: Option<Uuid>,
    pub segment_id: Option<Uuid>,
    pub group_by: Option<Grouping>,
    pub rate: Option<RateTypes>,
    pub funnel: Option<Vec<String>>,
    #[serde(skip)]
    pub limit: u16,
    #[serde(skip)]
    pub cursor: Option<String>,
}

impl AnalyticsQuery {
    pub fn validate(self, export: bool) -> Result<Analytics> {
        let interval = interval(&self.start, &self.end, &self.timezone)?;
        if export && (self.limit.is_some() || self.cursor.is_some()) {
            return Err(invalid("query_invalid"));
        }
        let limit = self.limit.unwrap_or(25);
        if !(1..=MAX_PAGE).contains(&limit)
            || self
                .cursor
                .as_ref()
                .is_some_and(|c| c.is_empty() || c.len() > MAX_CURSOR)
        {
            return Err(invalid("pagination_invalid"));
        }
        let type_filter = self.type_name.as_deref().map(type_name).transpose()?;
        let channel_filter = self.channel.as_deref().map(channel).transpose()?;
        // RA1: a variant is the variant of the profile's enrollment in one campaign.
        if (self.group_by == Some(Grouping::Variant) || self.ad_id.is_some())
            && self.campaign_id.is_none()
        {
            return Err(invalid("campaign_required"));
        }
        // RA4: a filter on type, channel or direction can remove a rate's or a
        // funnel's own types and turn a missing count into a meaningful-looking zero.
        let narrowed =
            type_filter.is_some() || channel_filter.is_some() || self.direction.is_some();
        let rate = match (self.rate_numerator, self.rate_denominator) {
            (None, None) => None,
            (Some(n), Some(d)) => {
                let pair = RateTypes {
                    numerator: type_name(&n)?,
                    denominator: type_name(&d)?,
                };
                if matches!(self.group_by, Some(Grouping::Type | Grouping::Channel)) {
                    return Err(invalid("rate_grouping"));
                }
                if narrowed {
                    return Err(invalid("rate_filter"));
                }
                Some(pair)
            }
            _ => return Err(invalid("rate_invalid")),
        };
        let funnel = match self.funnel {
            None => None,
            Some(raw) => {
                let steps = raw
                    .split(',')
                    .map(type_name)
                    .collect::<Result<Vec<_>>>()
                    .map_err(|_| invalid("funnel_invalid"))?;
                let mut unique = steps.clone();
                unique.sort();
                unique.dedup();
                if !(2..=MAX_FUNNEL_STEPS).contains(&steps.len()) || unique.len() != steps.len() {
                    return Err(invalid("funnel_invalid"));
                }
                if !matches!(
                    self.group_by,
                    None | Some(Grouping::Campaign | Grouping::Variant)
                ) {
                    return Err(invalid("funnel_grouping"));
                }
                if narrowed {
                    return Err(invalid("funnel_filter"));
                }
                Some(steps)
            }
        };
        Ok(Analytics {
            interval,
            store_id: self.store_id,
            type_name: type_filter,
            channel: channel_filter,
            direction: self.direction,
            campaign_id: self.campaign_id,
            ad_id: self.ad_id,
            segment_id: self.segment_id,
            group_by: self.group_by,
            rate,
            funnel,
            limit,
            cursor: self.cursor,
        })
    }
}

/// `GET /v1/campaigns/{id}/flow`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowQuery {
    pub start: String,
    pub end: String,
    pub timezone: String,
    pub ad_id: Option<Uuid>,
    pub segment_id: Option<Uuid>,
}
#[derive(Clone, Debug)]
pub struct Flow {
    pub interval: Interval,
    pub ad_id: Option<Uuid>,
    pub segment_id: Option<Uuid>,
}
impl FlowQuery {
    pub fn validate(self) -> Result<Flow> {
        Ok(Flow {
            interval: interval(&self.start, &self.end, &self.timezone)?,
            ad_id: self.ad_id,
            segment_id: self.segment_id,
        })
    }
}

/// The stage of a stopped enrollment (plan 03).
pub const STOPPED: &str = "stopped";
/// Stages seen in history but no longer listed are reported up to this many.
pub const MAX_UNLISTED: usize = 32;

/// Flow order: listed non-final stages, listed final stages, `stopped`, then
/// stages seen but no longer listed, in token order and bounded.
pub fn flow_order(
    stages: &[String],
    finals: &[String],
    seen: &[String],
) -> (Vec<(String, bool, bool)>, bool) {
    let mut order: Vec<(String, bool, bool)> = stages
        .iter()
        .filter(|s| !finals.contains(s))
        .map(|s| (s.clone(), true, false))
        .collect();
    order.extend(
        stages
            .iter()
            .filter(|s| finals.contains(s))
            .map(|s| (s.clone(), true, true)),
    );
    order.push((STOPPED.into(), true, true));
    let mut unlisted: Vec<String> = seen
        .iter()
        .filter(|s| s.as_str() != STOPPED && !stages.contains(s))
        .cloned()
        .collect();
    unlisted.sort();
    unlisted.dedup();
    let truncated = unlisted.len() > MAX_UNLISTED;
    order.extend(
        unlisted
            .into_iter()
            .take(MAX_UNLISTED)
            .map(|s| (s, false, false)),
    );
    (order, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::crm::Error;

    fn parse(encoded: &str) -> Result<Analytics> {
        let query: AnalyticsQuery =
            serde_urlencoded::from_str(encoded).map_err(|_| invalid("query_invalid"))?;
        query.validate(false)
    }
    /// Defaults with `extra` replacing or adding fields.
    fn q(extra: &[(&str, &str)]) -> Result<Analytics> {
        let mut pairs = vec![
            ("start", "2026-03-01T00:00:00Z"),
            ("end", "2026-04-01T00:00:00Z"),
            ("timezone", "Europe/Berlin"),
        ];
        for (k, v) in extra {
            match pairs.iter_mut().find(|(key, _)| key == k) {
                Some(slot) => slot.1 = v,
                None => pairs.push((k, v)),
            }
        }
        parse(&serde_urlencoded::to_string(&pairs).unwrap())
    }
    fn code(r: Result<Analytics>) -> &'static str {
        match r {
            Err(Error::Rejected { code, .. }) => code,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn attribution_activity_analytics_queries_follow_the_report_conventions() {
        assert_eq!(q(&[]).unwrap().interval.timezone, "Europe/Berlin");
        assert_eq!(
            code(parse(
                "start=2026-03-01T00:00:00Z&end=2026-04-01T00:00:00Z&end=2026-04-02T00:00:00Z&timezone=UTC"
            )),
            "query_invalid",
            "duplicate field"
        );
        assert_eq!(code(q(&[("bogus", "1")])), "query_invalid");
        assert!(
            q(&[
                ("start", "2026-01-01T00:00:00Z"),
                ("end", "2026-04-04T00:00:00Z")
            ])
            .is_ok(),
            "93 days"
        );
        assert_eq!(
            code(q(&[
                ("start", "2026-01-01T00:00:00Z"),
                ("end", "2026-04-04T00:00:01Z")
            ])),
            "interval_invalid"
        );
        assert_eq!(
            code(q(&[("end", "2026-03-01T00:00:00Z")])),
            "interval_invalid"
        );
        assert_eq!(code(q(&[("start", "2026-03-01")])), "interval_invalid");
        assert_eq!(code(q(&[("timezone", "Mars/Base")])), "timezone_invalid");
        assert_eq!(code(q(&[("limit", "101")])), "pagination_invalid");
        assert_eq!(code(q(&[("type", "nodot")])), "type_name_invalid");
        let exported = serde_urlencoded::from_str::<AnalyticsQuery>(
            "start=2026-03-01T00:00:00Z&end=2026-04-01T00:00:00Z&timezone=UTC&limit=5",
        )
        .unwrap()
        .validate(true);
        assert_eq!(
            code(exported),
            "query_invalid",
            "export takes no pagination"
        );
    }

    #[test]
    fn attribution_activity_analytics_refuse_ambiguous_rates_and_funnels() {
        let c = "00000000-0000-0000-0000-000000000001";
        assert_eq!(code(q(&[("group_by", "variant")])), "campaign_required");
        assert_eq!(code(q(&[("ad_id", c)])), "campaign_required");
        assert!(q(&[("group_by", "variant"), ("campaign_id", c)]).is_ok());
        let rate = [
            ("rate_numerator", "email.replied"),
            ("rate_denominator", "email.sent"),
        ];
        assert!(q(&rate).is_ok());
        assert_eq!(code(q(&rate[..1])), "rate_invalid");
        for g in ["type", "channel"] {
            assert_eq!(
                code(q(&[rate[0], rate[1], ("group_by", g)])),
                "rate_grouping"
            );
        }
        for f in [
            ("type", "email.sent"),
            ("channel", "email"),
            ("direction", "outbound"),
        ] {
            assert_eq!(code(q(&[rate[0], rate[1], f])), "rate_filter", "{f:?}");
            assert_eq!(
                code(q(&[("funnel", "email.sent,email.replied"), f])),
                "funnel_filter"
            );
        }
        assert!(q(&[("funnel", "a.b,c.d,e.f")]).is_ok());
        assert_eq!(code(q(&[("funnel", "a.b")])), "funnel_invalid");
        assert_eq!(code(q(&[("funnel", "a.b,a.b")])), "funnel_invalid");
        assert_eq!(code(q(&[("funnel", "a.b,c.d,")])), "funnel_invalid");
        let nine = (1..=9)
            .map(|i| format!("s.t{i}"))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(code(q(&[("funnel", &nine)])), "funnel_invalid");
        for g in ["day", "type", "channel"] {
            assert_eq!(
                code(q(&[("funnel", "a.b,c.d"), ("group_by", g)])),
                "funnel_grouping"
            );
        }
    }

    #[test]
    fn attribution_campaign_flow_orders_listed_final_stopped_then_unlisted() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let (order, truncated) = flow_order(
            &s(&["new", "won", "talk", "lost"]),
            &s(&["won", "lost"]),
            &s(&["zeta", "old", "stopped", "talk", "old"]),
        );
        let names: Vec<&str> = order.iter().map(|o| o.0.as_str()).collect();
        assert_eq!(
            names,
            ["new", "talk", "won", "lost", "stopped", "old", "zeta"]
        );
        assert!(!truncated);
        assert_eq!(order[5], ("old".into(), false, false));
        let many: Vec<String> = (0..40).map(|i| format!("x{i:02}")).collect();
        let (order, truncated) = flow_order(&[], &[], &many);
        assert_eq!(order.len(), 1 + MAX_UNLISTED);
        assert!(truncated);
    }
}
