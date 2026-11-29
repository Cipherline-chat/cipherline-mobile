package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.core.Core
import uniffi.cl_ffi.OwnEntranceSoundFfi
import kotlinx.coroutines.flow.MutableStateFlow

/** YOUR custom sound as the core holds it (encrypted database; synced to your other devices). [version] bumps on every change here. */
object OwnEntranceSound {
    val version = MutableStateFlow(0)
    fun current(): OwnEntranceSoundFfi? = runCatching { Core.engine.ownEntranceSound() }.getOrNull()
    fun changed() { version.value++ }
}
