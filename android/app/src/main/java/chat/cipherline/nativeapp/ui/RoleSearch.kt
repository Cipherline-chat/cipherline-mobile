package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClSearchField
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone

// ROLE SEARCH (owner 2026-11-20: "if there's more than 10 then have a search", like PC). Desktop
// rolePickerModel.ts: ROLE_SEARCH_THRESHOLD = 10, `rowCount > 10` shows the box, case-insensitive
// substring on the name, placeholder "Search N roles", empty state "No roles match “q”". ONE rule for
// every place roles are listed or picked (channel / category access chips, Advanced permissions'
// "Add a role", Server settings → Roles, a member's roles, the role editor's preview chips).

/** Above this many roles a list / picker grows a search field (desktop ROLE_SEARCH_THRESHOLD). */
internal const val ROLE_SEARCH_THRESHOLD = 10

/** 10 or fewer → no search; 11+ → search. */
internal fun showRoleSearch(count: Int): Boolean = count > ROLE_SEARCH_THRESHOLD

/** Case-insensitive substring on the name; a blank query keeps everything. [keep] stays in (picked roles never vanish). */
internal fun <T> filterRoles(items: List<T>, query: String, name: (T) -> String, keep: (T) -> Boolean = { false }): List<T> {
    val q = query.trim().lowercase()
    if (q.isEmpty()) return items
    return items.filter { keep(it) || name(it).lowercase().contains(q) }
}

/** The app's search field with its clear button (`clearable`); "Search N roles". */
@Composable
internal fun RoleSearchField(count: Int, query: String, onQuery: (String) -> Unit, modifier: Modifier = Modifier, noun: String = "roles") =
    ClSearchField(query, onQuery, "Search $count $noun", modifier, clearable = true)

/** The empty result: No roles match “q”. */
@Composable
internal fun NoRolesMatch(query: String, modifier: Modifier = Modifier, noun: String = "roles") =
    ClText("No $noun match “${query.trim()}”", Cl.Roles.caption, ClTone.Tertiary, modifier = modifier.padding(horizontal = 6.dp, vertical = 6.dp))
