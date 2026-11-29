import Foundation

/// App Store compliance policy for everything that mentions paying (docs/store-compliance.md).
///
/// Cipherline Pro is bought on the website / desktop app, never through StoreKit. Guideline 3.1.1(a) and 3.1.3
/// forbid buttons, external links and calls to action that direct people to another way to buy in every
/// storefront except the United States (and there the commission terms are still being fixed in court), so the
/// DEFAULT is status only: the plan and what it includes, but no price, no Upgrade / Manage / Update-payment
/// button or link, no website name beside a payment, no trial-ending sales sheet and no founder offer.
///
/// This is the ONE place to change that. Moving to the US link-out rules, the EU external-offer entitlement or
/// StoreKit later is an owner decision (docs/store-compliance.md): flip the values here; no screen needs
/// editing. The Android twin (`StorePolicy.kt`) has its own, independent values.
enum StorePolicy {
    /// Show plan prices ("$4.99/mo", founding price, trial-ending price sheet).
    static let showPrices = false
    /// Show buttons / links that lead to a place where the plan is bought or managed.
    static let purchaseLinks = false
    /// May the gift card redeem a gift bought elsewhere ("Accept gift")? ON by owner decision (2026-11-18). 3.1.1 bars
    /// "mechanisms to unlock functionality" other than in-app purchase and says nothing about redeeming something
    /// bought elsewhere (unconfirmed): the risk is accepted; set false to show the card read-only with neutral text.
    static let giftRedeem = true

    /// The JSON the Rust core takes (`cl_sync::store_policy::StorePolicy::from_json`).
    static let json = "{\"show_prices\":\(showPrices),\"purchase_links\":\(purchaseLinks),\"gift_redeem\":\(giftRedeem)}"

    /// Server-storage grace-card actions that would send the owner to buy ("Keep Pro", "Subscribe again").
    static func allowsAction(_ a: String) -> Bool { purchaseLinks || (a != "keep_pro" && a != "resubscribe") }
}
