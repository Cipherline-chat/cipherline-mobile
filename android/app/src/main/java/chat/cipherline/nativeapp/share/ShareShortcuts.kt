package chat.cipherline.nativeapp.share

import android.content.Context
import android.content.Intent
import androidx.core.app.Person
import androidx.core.content.LocusIdCompat
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.core.PendingActions
import chat.cipherline.nativeapp.core.Push

/**
 * Sharing Shortcuts (Direct Share, share-redo): the chats and channels you use most recently appear in the system share sheet's top row.
 * Each is a long-lived dynamic shortcut in [CATEGORY]; `res/xml/shortcuts.xml` maps that category to [ShareActivity], which preselects
 * the shortcut's destination (`EXTRA_SHORTCUT_ID`). The notification code pushes shortcuts with the same ids (conversation / channel
 * id) for its conversation banners and adds the same category, so a banner never takes a chat out of the share sheet.
 */
object ShareShortcuts {
    /** Must match `res/xml/shortcuts.xml`. */
    const val CATEGORY = "chat.cipherline.app.category.SHARE_TARGET"
    val CATEGORIES = setOf(CATEGORY)
    private const val COUNT = 4

    /** Settings -> Privacy -> "Show chats in share suggestions" (B6). Default ON; stored only when the person flips it. */
    const val KEY = "privacy.share_suggestions"

    /** Fails CLOSED: a store that cannot be read counts as off, so nothing is published on a guess. */
    fun enabled(): Boolean = runCatching { Core.engine.settingChecked(KEY) != "false" }.getOrDefault(false)

    /** The pure rule (a stored value other than "false" is on); the unit test pins it. */
    fun isOn(stored: String?): Boolean = stored != "false"

    /** Delete every published share target / conversation shortcut (setting turned off, sign-out, account switch). */
    fun clear(context: Context) {
        runCatching {
            // A long-lived shortcut outlives removeAllDynamicShortcuts as a "cached" one (the system keeps it for its conversation / share ranking), so remove those by id too.
            val ids = ShortcutManagerCompat.getDynamicShortcuts(context).map { it.id }
            ShortcutManagerCompat.removeAllDynamicShortcuts(context)
            if (ids.isNotEmpty()) ShortcutManagerCompat.removeLongLivedShortcuts(context, ids)
        }
    }

    /** The Settings toggle: save, and on "off" delete what is already published. Returns whether the value was saved (a failed save changes nothing). */
    fun setEnabled(context: Context, on: Boolean): Boolean {
        if (runCatching { Core.engine.setSetting(KEY, on.toString()) }.isFailure) return false
        if (!on) clear(context)
        return true
    }

    /** Publish the newest places as share targets. Off the main thread (reads the store). */
    fun publish(context: Context) {
        if (!Core.isOpen || !runCatching { Core.engine.isSignedIn() }.getOrDefault(false)) return
        if (!enabled()) { clear(context); return }   // B6
        val recent = runCatching { Core.engine.shareRecentTargets(COUNT.toUInt()) }.getOrDefault(emptyList())
        val max = runCatching { ShortcutManagerCompat.getMaxShortcutCountPerActivity(context) }.getOrDefault(COUNT).coerceAtLeast(1)
        recent.take(minOf(COUNT, max)).forEachIndexed { rank, t ->
            runCatching { ShortcutManagerCompat.pushDynamicShortcut(context, build(context, t.id, t.kind, t.title, t.serverName, t.otherUserId, rank)) }
        }
    }

    /** Something was just sent from the share sheet or a chat: refresh the set in the background. */
    fun reported(context: Context) {
        val app = context.applicationContext
        Thread { runCatching { publish(app) } }.apply { priority = Thread.MIN_PRIORITY; isDaemon = true }.start()
    }

    fun build(context: Context, id: String, kind: String, title: String, serverName: String?, otherUserId: String?, rank: Int): ShortcutInfoCompat {
        val channel = kind == "channel"
        val label = ShareCopy.place(title, channel)
        val open = PendingActions.intent(context).setAction(Intent.ACTION_VIEW).putExtra(Push.EXTRA_CONVERSATION, id)
        return ShortcutInfoCompat.Builder(context, id)
            .setShortLabel(label)
            .setLongLabel(if (channel && serverName != null) "$label · $serverName" else label)
            .setLongLived(true)
            .setRank(rank)
            .setCategories(CATEGORIES)
            .setIcon(IconCompat.createWithBitmap(if (kind == "dm" && otherUserId != null) Push.callerBitmap(context, otherUserId, title, 0) else Push.initialsBitmap(context, id, title)))
            .setIntent(open)
            .setLocusId(LocusIdCompat(id))
            .apply { if (kind == "dm" && otherUserId != null) setPerson(Person.Builder().setName(title).setKey(otherUserId).build()) }
            .build()
    }
}
