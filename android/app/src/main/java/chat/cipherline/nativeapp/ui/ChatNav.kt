package chat.cipherline.nativeapp.ui

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch

/** Cross-screen requests from message rows: open a server (invite card "Go to Server"), show an invite (a link in text). */
object ChatNav {
    /** A server id the app should open on the Servers tab. MainActivity consumes it. */
    val openServer = MutableStateFlow<String?>(null)
    /** The Servers tab selects this server (set with [openServer]; the tab may already be showing). */
    val selectServer = MutableStateFlow<String?>(null)
    /** An invite code to show in the invite sheet. */
    val invite = MutableStateFlow<String?>(null)
    /** "Add a friend" from elsewhere (the New message sheet): Friends opens its add dialog (UT-N). */
    val addFriend = MutableStateFlow(false)
}

/** Open a tapped link: a Cipherline invite URL opens the invite flow in-app (desktop onInviteClick), anything else the browser. */
fun openLink(context: android.content.Context, url: String, label: String? = null) {
    val code = uniffi.cl_ffi.inviteCodeOf(url)
    if (code != null) { ChatNav.invite.value = code; return }
    // App themes: a theme link in a message opens the theme preview page in the app (never the browser, never fetched).
    if (uniffi.cl_ffi.themeIsLink(url)) { ThemeLinks.pending = uniffi.cl_ffi.themeCodeFromOpenedUrl(url) ?: url.substringAfter('#', url); return }
    // A friend's profile-share link in a message: look the person up and open their profile (App Links would bounce it back to us anyway).
    FriendLink.codeOf(url)?.let { code ->
        kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + kotlinx.coroutines.Dispatchers.Main).launch {
            if (!FriendLink.openProfile(code)) android.widget.Toast.makeText(context, FriendLink.NO_MATCH, android.widget.Toast.LENGTH_LONG).show()
        }
        return
    }
    // Everything else: the leaving-Cipherline check (look-alike / punycode / user@ addresses are "suspicious" there and always shown raw).
    openExternalLink(context, url, label = label)
}
