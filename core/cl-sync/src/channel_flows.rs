//! Channel-flows lane (mobile redesign of channel create / edit): what the Calls-channel settings rows
//! show. The channel record already carries the API's `member_limit` / `max_calls` /
//! `end_call_when_starter_leaves`; this names the view so the settings hub can show current values
//! (the old desktop-shaped form could only "leave blank to keep").
use crate::servers::Channel;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallSettings {
    /// People allowed in one call (`None` = no limit).
    pub member_limit: Option<u32>,
    /// Calls running at once (`None` = no limit).
    pub max_calls: Option<u32>,
    pub end_call_when_starter_leaves: bool,
}

impl CallSettings {
    /// A zero limit is "no limit", like the API's `null` (the server never stores 0).
    pub fn of(c: &Channel) -> Self {
        Self {
            member_limit: c.member_limit.filter(|n| *n > 0),
            max_calls: c.max_calls.filter(|n| *n > 0),
            end_call_when_starter_leaves: c.end_call_when_starter_leaves,
        }
    }
}

impl crate::Engine {
    /// The Calls-channel settings of `channel_id` from the cached layout (defaults when unknown).
    pub fn channel_call_settings(&self, server_id: &str, channel_id: &str) -> CallSettings {
        self.server_layout(server_id)
            .and_then(|l| l.channels.into_iter().find(|c| c.channel_id == channel_id))
            .map(|c| CallSettings::of(&c))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_and_end_on_leave_come_through() {
        let c = Channel { kind: "huddle".into(), member_limit: Some(10), max_calls: Some(3), end_call_when_starter_leaves: true, ..Default::default() };
        assert_eq!(CallSettings::of(&c), CallSettings { member_limit: Some(10), max_calls: Some(3), end_call_when_starter_leaves: true });
    }

    #[test]
    fn zero_or_missing_is_no_limit() {
        let c = Channel { kind: "huddle".into(), member_limit: Some(0), max_calls: None, ..Default::default() };
        assert_eq!(CallSettings::of(&c), CallSettings::default());
    }
}
