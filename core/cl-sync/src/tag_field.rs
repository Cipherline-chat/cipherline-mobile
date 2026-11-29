//! The user-editable `#1234` tag (profile-polish A3) — a mirror of desktop `utils/discriminatorField.ts`
//! for the field's UX. MIRROR ONLY: `POST /v1/auth/discriminator` enforces Pro (403), the 1..9999
//! range (400) and uniqueness (409); this only lets a person see "not allowed" before they submit.

pub const ZERO_MESSAGE: &str = "#0000 is not available. Choose a number from 0001 to 9999.";
pub const FORMAT_MESSAGE: &str = "Use 1 to 4 digits (0001-9999).";
pub const PRO_MESSAGE: &str = "Changing your #number is a Pro feature.";
pub const TRIAL_MESSAGE: &str = "Changing your #number unlocks once you are on paid Pro. It is not included in the free trial.";

/// Digits only, at most 4 (a pasted "#0042" becomes "0042").
pub fn clean_draft(raw: &str) -> String {
    raw.chars().filter(|c| c.is_ascii_digit()).take(4).collect()
}

/// Mirror of the server's `BillingService.canChangeDiscriminator` from `GET /billing/status`:
/// paying (or comped — the server reports a live comp as `active`) and entitled; a trial is NOT enough.
pub fn can_change(effective_status: Option<&str>, subscription_status: Option<&str>) -> bool {
    effective_status == Some("active") && matches!(subscription_status, Some("active" | "canceled_pending" | "past_due"))
}

#[derive(Clone, Debug, PartialEq)]
pub enum TagState {
    /// Free or trial: read-only; the message says why (trial copy differs).
    Locked { trial: bool, message: String },
    Unchanged,
    Invalid { message: String },
    Ok { value: u32 },
}

pub fn field_state(draft: &str, current: Option<u32>, can_change: bool, is_trial: bool) -> TagState {
    if !can_change {
        return TagState::Locked { trial: is_trial, message: (if is_trial { TRIAL_MESSAGE } else { PRO_MESSAGE }).into() };
    }
    let v = draft.trim();
    if v.is_empty() { return TagState::Unchanged; }
    if v.len() > 4 || !v.chars().all(|c| c.is_ascii_digit()) { return TagState::Invalid { message: FORMAT_MESSAGE.into() }; }
    let n: u32 = v.parse().unwrap_or(0);
    if n == 0 { return TagState::Invalid { message: ZERO_MESSAGE.into() }; }
    if Some(n) == current { return TagState::Unchanged; }
    TagState::Ok { value: n }
}

/// What a server refusal means for the field (status code + its message).
pub fn save_error(status: u16, server_message: Option<&str>) -> String {
    match status {
        400 => server_message.filter(|m| !m.is_empty()).unwrap_or(FORMAT_MESSAGE).into(),
        403 => PRO_MESSAGE.into(),
        409 => server_message.filter(|m| !m.is_empty()).unwrap_or("That number is taken. Try another number.").into(),
        429 => "Too many changes. Try again in an hour.".into(),
        404 => "Changing your #number isn’t available on this server yet.".into(),
        _ => "Couldn’t change your #number. Try again.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean() {
        assert_eq!(clean_draft("#0042"), "0042");
        assert_eq!(clean_draft("12345"), "1234");
        assert_eq!(clean_draft("a1b2"), "12");
    }

    #[test]
    fn gate_mirrors_server() {
        assert!(can_change(Some("active"), Some("active")));
        assert!(can_change(Some("active"), Some("canceled_pending")));
        assert!(can_change(Some("active"), Some("past_due")));
        assert!(!can_change(Some("active"), Some("trial")));
        assert!(!can_change(Some("expired"), Some("active")));
        assert!(!can_change(None, None));
    }

    #[test]
    fn states() {
        assert_eq!(field_state("1", Some(5), false, true), TagState::Locked { trial: true, message: TRIAL_MESSAGE.into() });
        assert_eq!(field_state("1", Some(5), false, false), TagState::Locked { trial: false, message: PRO_MESSAGE.into() });
        assert_eq!(field_state("", Some(5), true, false), TagState::Unchanged);
        assert_eq!(field_state("0005", Some(5), true, false), TagState::Unchanged);
        assert_eq!(field_state("0000", Some(5), true, false), TagState::Invalid { message: ZERO_MESSAGE.into() });
        assert_eq!(field_state("12a", Some(5), true, false), TagState::Invalid { message: FORMAT_MESSAGE.into() });
        assert_eq!(field_state("12345", Some(5), true, false), TagState::Invalid { message: FORMAT_MESSAGE.into() });
        assert_eq!(field_state("0042", Some(5), true, false), TagState::Ok { value: 42 });
        assert_eq!(field_state("9999", None, true, false), TagState::Ok { value: 9999 });
    }

    #[test]
    fn errors() {
        assert_eq!(save_error(403, Some("x")), PRO_MESSAGE);
        assert_eq!(save_error(409, Some("bob#0042 is taken. Try another number.")), "bob#0042 is taken. Try another number.");
        assert!(save_error(429, None).contains("hour"));
        assert!(save_error(404, None).contains("isn’t available"));
    }
}
