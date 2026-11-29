package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.collectAsState
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonRow
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClSheet
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import kotlinx.coroutines.flow.MutableStateFlow

/**
 * L-11: on the confirmations that hand something sensitive to another device (approve a new device, send history), a touch that arrives
 * while another app's window is drawn over ours is dropped (tap-jacking), and on Android 12+ overlay windows are hidden while it is open.
 */
@Composable
fun ObscuredTouchGuard() {
    val view = LocalView.current
    DisposableEffect(view) {
        val old = view.filterTouchesWhenObscured
        view.filterTouchesWhenObscured = true
        val w = (view.parent as? androidx.compose.ui.window.DialogWindowProvider)?.window
        if (android.os.Build.VERSION.SDK_INT >= 31) runCatching { w?.setHideOverlayWindows(true) }
        onDispose {
            view.filterTouchesWhenObscured = old
            if (android.os.Build.VERSION.SDK_INT >= 31) runCatching { w?.setHideOverlayWindows(false) }
        }
    }
}
