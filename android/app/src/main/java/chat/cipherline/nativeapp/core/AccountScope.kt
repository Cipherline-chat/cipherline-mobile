package chat.cipherline.nativeapp.core

import android.content.Context

/**
 * Everything the UI process keeps in memory about the signed-in ACCOUNT (decoded avatars and
 * media, notification state, one-shot navigation requests, call banners, …). The engine is one
 * object per process but accounts come and go: [reset] runs when a session ends, so a re-sign-in
 * (same user or another) starts from the core's data only and nothing of the previous account
 * is shown. (daily-fixes #1: the Servers rail kept the previous session's list.)
 */
object AccountScope {
    fun reset(context: Context) {
        Avatars.clear()
        chat.cipherline.nativeapp.ui.ServerEmojis.clear()
        chat.cipherline.nativeapp.ui.ServerImages.clear()
        chat.cipherline.nativeapp.ui.ServerPaneCache.clear()
        chat.cipherline.nativeapp.ui.PersonalEmojis.clear()
        chat.cipherline.nativeapp.ui.OwnStatus.clear()
        chat.cipherline.nativeapp.ui.ProfileCache.clear()
        chat.cipherline.nativeapp.ui.Billing.clear()
        chat.cipherline.nativeapp.ui.MediaMemory.clear()
        chat.cipherline.nativeapp.ui.ReactionFailures.clear()
        chat.cipherline.nativeapp.ui.DraftsVersion.bump()
        Push.clearAccount(context)
        chat.cipherline.nativeapp.ui.ChatNav.openServer.value = null
        chat.cipherline.nativeapp.ui.ChatNav.selectServer.value = null
        chat.cipherline.nativeapp.ui.ChatNav.invite.value = null
        chat.cipherline.nativeapp.ui.ProfileNav.userId.value = null
        chat.cipherline.nativeapp.ui.ProfileNav.serverId.value = null
        chat.cipherline.nativeapp.ui.SafetyNav.target.value = null
        chat.cipherline.nativeapp.ui.ServerCallNav.sheet.value = null
        chat.cipherline.nativeapp.ui.onboarding.SettingsNav.pane.value = null
        chat.cipherline.nativeapp.ui.onboarding.OnboardingGate.active.value = false
        chat.cipherline.nativeapp.ui.onboarding.OnboardingGate.resolved.value = false
        chat.cipherline.nativeapp.ui.DeviceSetupGate.reset()   // the next session's storage question goes first again
        chat.cipherline.nativeapp.calls.CallRejoin.offer.value = null
        chat.cipherline.nativeapp.calls.CallRejoin.busy.value = false
        chat.cipherline.nativeapp.calls.CallRejoin.dropped.value = false
    }
}
