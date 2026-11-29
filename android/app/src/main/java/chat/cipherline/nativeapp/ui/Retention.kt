package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone

/** A shorter retention window waiting for confirmation (desktop StorageSettings `pendingChange`). */
class RetentionChange(
    val title: String,
    /** Items already outside the new window. */
    val count: UInt,
    val noun: String,
    val apply: () -> Unit,
    val removeNow: () -> Unit,
)

/**
 * Desktop's shorten-confirm card: how many items fall outside the new window, then
 * "Let Cleanup Handle It" (the sweep removes them within a few minutes) or "Remove N Now".
 * With nothing outside the window it is a plain Apply.
 */
@Composable
fun RetentionConfirm(change: RetentionChange, onDone: () -> Unit) {
    val n = change.count.toLong()
    Column(
        Modifier.fillMaxWidth().padding(top = 10.dp)
            .background(Cl.Colors.surface, RoundedCornerShape(12.dp))
            .border(1.dp, Cl.Colors.border, RoundedCornerShape(12.dp))
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText(change.title, Cl.Roles.bodyStrong)
            ClText(
                if (n > 0) "%,d ${change.noun} are outside this window right now. The automatic cleanup will remove them within a few minutes; or remove them immediately.".format(n)
                else "No existing ${change.noun} fall outside this window yet.",
                Cl.Roles.caption, ClTone.Secondary,
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ClButton(if (n > 0) "Let Cleanup Handle It" else "Apply", { change.apply(); onDone() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
            if (n > 0) ClButton("Remove %,d Now".format(n), { change.apply(); change.removeNow(); onDone() }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm)
        }
        ClButton("Cancel", onDone, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
    }
}
