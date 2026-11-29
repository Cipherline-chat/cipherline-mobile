package chat.cipherline.nativeapp.ui

/**
 * Google Play compliance policy for everything that mentions paying (docs/store-compliance.md).
 *
 * Cipherline Pro is bought on the website / desktop app, never through Play Billing. Play's Payments policy
 * (section 4) forbids steering users to another payment method from the app unless the app is enrolled in
 * an external-offers / alternative-billing program, so the DEFAULT is status only: show the plan and what it
 * includes, but no price, no Upgrade / Manage / Update-payment button or link, no website name beside a
 * payment, no trial-ending sales sheet and no founder offer.
 *
 * This is the ONE place to change that. Moving to an external-content-links program, or to Play Billing,
 * is an owner decision (docs/store-compliance.md): flip the flags here after enrolment; no screen needs editing.
 * The same object exists for iOS (`StorePolicy.swift`) with its own, independent values.
 */
object StorePolicy {
    /** Show plan prices ("$4.99/mo", founding price, trial-ending price sheet). */
    const val SHOW_PRICES = false
    /** Show buttons / links that lead to a place where the plan is bought or managed. */
    const val PURCHASE_LINKS = false
    /** May the gift card redeem a gift bought elsewhere ("Accept gift")? Play's policies do not address it (unconfirmed). */
    const val GIFT_REDEEM = true

    /** The JSON the Rust core takes (`cl_sync::store_policy::StorePolicy::from_json`). */
    val json: String = """{"show_prices":$SHOW_PRICES,"purchase_links":$PURCHASE_LINKS,"gift_redeem":$GIFT_REDEEM}"""

    /** Server-storage grace-card actions that would send the owner to buy ("Keep Pro", "Subscribe again"). */
    fun allowsAction(a: String): Boolean = PURCHASE_LINKS || (a != "keep_pro" && a != "resubscribe")
}
