use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy)]
pub(super) enum Period {
    FiveHours,
    SevenDays,
}

impl Period {
    fn minutes(self) -> u64 {
        match self {
            Self::FiveHours => 300,
            Self::SevenDays => 10_080,
        }
    }

    fn label(self) -> &'static str {
        i18n::text(match self {
            Self::FiveHours => "codex.usage_five_hours",
            Self::SevenDays => "codex.usage_seven_days",
        })
    }
}

#[derive(Default, PartialEq, Eq)]
pub(super) enum Usage {
    #[default]
    Unavailable,
    Loading,
    Measured(Vec<Window>),
}

#[derive(PartialEq, Eq)]
pub(super) struct Window {
    remaining: u8,
    minutes: Option<u64>,
    resets: Option<u64>,
    spending: bool,
}

pub(super) struct UsageRow {
    pub label: String,
    pub value: Option<String>,
    pub reset: Option<String>,
}

impl Usage {
    pub fn from_payload(payload: &Value) -> Option<Self> {
        let snapshot = payload["rateLimitsByLimitId"]
            .get("codex")
            .or_else(|| payload.get("rateLimits"))?;
        if snapshot["limitId"].as_str().is_some_and(|id| id != "codex") {
            return None;
        }
        let mut windows: Vec<_> = ["primary", "secondary"]
            .into_iter()
            .filter_map(|key| {
                let window = &snapshot[key];
                Some(Window {
                    remaining: (100 - window["usedPercent"].as_i64()?.clamp(0, 100)) as u8,
                    minutes: window["windowDurationMins"]
                        .as_u64()
                        .filter(|minutes| *minutes > 0),
                    resets: window["resetsAt"].as_u64(),
                    spending: false,
                })
            })
            .collect();
        let spending = &snapshot["individualLimit"];
        if let Some(remaining) = spending["remainingPercent"].as_i64() {
            windows.push(Window {
                remaining: remaining.clamp(0, 100) as u8,
                minutes: None,
                resets: spending["resetsAt"].as_u64(),
                spending: true,
            });
        }
        Some(if windows.is_empty() {
            Self::Unavailable
        } else {
            Self::Measured(windows)
        })
    }

    pub fn remaining(&self, period: Period) -> Option<u8> {
        match self {
            Self::Measured(windows) => windows
                .iter()
                .find(|window| window.minutes == Some(period.minutes()))
                .map(|window| window.remaining),
            _ => None,
        }
    }

    pub fn caption(&self, period: Period) -> String {
        let amount = match self.remaining(period) {
            Some(percent) => i18n::message("codex.usage_left", &[percent.to_string()]),
            None if *self == Self::Loading => i18n::text("codex.usage_loading").into(),
            None => i18n::text("codex.usage_no_data_short").into(),
        };
        format!("{} · {amount}", period.label())
    }

    pub fn details(&self) -> Vec<UsageRow> {
        let Self::Measured(windows) = self else {
            let label = if *self == Self::Unavailable {
                i18n::text("codex.usage_no_data").into()
            } else {
                i18n::text("codex.usage_loading").into()
            };
            return vec![UsageRow {
                label,
                value: None,
                reset: None,
            }];
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs());
        windows
            .iter()
            .enumerate()
            .map(|(index, window)| {
                let period = match window.minutes {
                    _ if window.spending => i18n::text("codex.usage_budget").into(),
                    Some(300) => Period::FiveHours.label().into(),
                    Some(10_080) => Period::SevenDays.label().into(),
                    Some(minutes) => {
                        i18n::message("codex.usage_period_limit", &[duration(minutes)])
                    }
                    None => i18n::text(if index == 0 {
                        "codex.usage_primary"
                    } else {
                        "codex.usage_secondary"
                    })
                    .into(),
                };
                let reset = window.resets.filter(|&reset| reset > now).map(|reset| {
                    i18n::message(
                        "codex.usage_resets",
                        &[duration((reset - now).div_ceil(60))],
                    )
                });
                UsageRow {
                    label: period,
                    value: Some(i18n::message(
                        "codex.usage_left",
                        &[window.remaining.to_string()],
                    )),
                    reset,
                }
            })
            .collect()
    }
}

fn duration(minutes: u64) -> String {
    let (days, remainder) = (minutes / 1440, minutes % 1440);
    let (hours, minutes) = (remainder / 60, remainder % 60);
    let mut parts = Vec::with_capacity(2);
    if days > 0 {
        parts.push(i18n::message("codex.usage_days", &[days.to_string()]));
    }
    if hours > 0 {
        parts.push(i18n::message("codex.usage_hours", &[hours.to_string()]));
    }
    if days == 0 && (minutes > 0 || parts.is_empty()) {
        parts.push(i18n::message("codex.usage_minutes", &[minutes.to_string()]));
    }
    parts.join(" ")
}
