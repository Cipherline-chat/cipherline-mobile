package chat.cipherline.nativeapp.calls

import android.content.Context
import android.util.Base64
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.CallKeyFfi
import uniffi.cl_ffi.CallSessionFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.IncomingCallFfi

/**
 * The one call this device is in (or ringing for), driving [CallRoom] from the core's call
 * engine (docs/handoff/calls-core.md, docs/handoff/srv-calls.md). Order, as desktop: REST start /
 * accept / join → key gate (fail closed: no key, no connect) → install key → connect LiveKit →
 * report state to the core → follow key changes.
 *
 * Three room sources:
 *  - [Source.Dm]: DM / group call; key = the `call_key` (call_key_gate).
 *  - [Source.Huddle]: a call in a server Calls channel; key = HKDF over the Calls CHANNEL's Sender
 *    Key (`voice_key_gate(huddleId)`, desktop useCallsChannelKey) — never the call id.
 *  - [Source.Voice]: a legacy voice channel; key = the same derivation over the voice channel.
 */
object CallManager {
    sealed interface Source {
        data class Dm(val conversationId: String) : Source
        data class Huddle(val serverId: String?, val huddleId: String, val callId: String) : Source
        data class Voice(val serverId: String?, val channelId: String, val sessionId: String) : Source
    }

    sealed interface State {
        data object Idle : State
        /** Someone is calling. */
        data class Ringing(val call: IncomingCallFfi) : State
        /** REST done (or in flight); waiting on the room key. [stalled] = "taking longer than usual". */
        data class Securing(val title: String, val stalled: Boolean, val source: Source? = null) : State
        data class InCall(val room: CallRoom, val title: String, val callId: String, val source: Source) : State
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val _state = MutableStateFlow<State>(State.Idle)
    val state: StateFlow<State> = _state
    private val _notice = MutableStateFlow<String?>(null)
    /** One-line info for the user (desktop toasts), cleared by the UI. */
    val notice: StateFlow<String?> = _notice
    /** The call page is folded into the in-app call bar (browse while in a call). */
    val minimized = MutableStateFlow(false)
    val deafened = MutableStateFlow(false)
    /** Desktop JoiningControlBar: mute / deafen pressed while the call is still "Securing…" — applied the moment it connects. */
    val joinMuted = MutableStateFlow(false)
    val joinDeafened = MutableStateFlow(false)
    /** A 429 on a join / start: call buttons cool down until then (desktop callJoinFlow cooldownMs). */
    @Volatile private var cooldownUntil = 0L
    /** The mic was already off when the person deafened: undeafen leaves it off (desktop wasMutedBeforeDeafenRef). */
    private var wasMutedBeforeDeafen = false
    /** Moderator state for ME (from `call:media_state`): the token / LiveKit enforce it. */
    val serverMuted = MutableStateFlow(false)
    val serverDeafened = MutableStateFlow(false)
    /** "Leave current call?" — the call the person tapped while already in one (desktop pendingServerJoin). */
    val switchPrompt = MutableStateFlow<Pair<String, () -> Unit>?>(null)
    /** Listen-only (CONNECT without SPEAK, or a token with no microphone grant): no mic at all. */
    val listenOnly = MutableStateFlow(false)
    /** Desktop SoloKickDialog: "You were removed from the call because you were alone…". */
    val soloKicked = MutableStateFlow(false)
    /** Paid / trial (desktop useSubscription().isPaid) — the UX mirror for camera; refreshed from
     *  `GET /billing/status` at start and on every call (nothing else on Android refreshed it, so
     *  a trial account was told video is Pro-only). The LiveKit token still enforces it. */
    val paid = MutableStateFlow(false)

    fun refreshPaid() {
        scope.launch { runCatching { paid.value = Core.engine.refreshEntitlements() } }
    }
    /** A second call ringing while this device is in one (desktop keeps ringing; Accept asks to switch). */
    val waiting = MutableStateFlow<IncomingCallFfi?>(null)
    /** This device placed the call (ringback plays); false when joining a live call or answering. */
    @Volatile private var startedByMe = false
    /** Did THIS phone start the current call (achievements: only the starter of a call is its host). */
    fun wasStartedByMe() = startedByMe
    private var job: Job? = null
    private var session: CallSessionFfi? = null
    private lateinit var app: Context

    @Volatile private var started = false

    @Synchronized
    fun init(context: Context) {
        if (started) return
        started = true
        app = context.applicationContext
        paid.value = runCatching { Core.engine.isPaid() }.getOrDefault(false)
        refreshPaid()
        CallSounds.init(app)
        CallOs.attach(app, scope)
        CallBeta.attach(scope) // diagnostics lane: per-call quality summary + closed-beta call reports (observes `state`)
        scope.launch {
            Core.events.collect { e ->
                when (e) {
                    is EngineEventFfi.IncomingCall -> when (_state.value) {
                        is State.Idle -> {
                            _state.value = State.Ringing(e.call)
                            IncomingCallNotifier.show(app, e.call)
                        }
                        // Busy (desktop keeps ringing over an active call; accepting asks to switch).
                        else -> {
                            waiting.value = e.call
                            IncomingCallNotifier.show(app, e.call)
                        }
                    }
                    is EngineEventFfi.CallRingStopped -> {
                        val s = _state.value
                        // N9: a ring that ran out unanswered, or whose caller hung up while it rang, leaves a "Missed call" notification
                        // (caller name only). The core remembers the call as shown, so the server's record of it is only acked later.
                        if (e.reason == "timeout" || e.reason == "ended") {
                            val c = (s as? State.Ringing)?.call?.takeIf { it.callId == e.callId } ?: waiting.value?.takeIf { it.callId == e.callId }
                            c?.let { IncomingCallNotifier.missed(app, it) }
                        }
                        // Another device of ours answered or declined: the ring just stops here, quietly (no "call ended" cue).
                        val elsewhere = e.reason == "answered_elsewhere" || e.reason == "declined_elsewhere"
                        if (s is State.Ringing && s.call.callId == e.callId) { _state.value = State.Idle; if (!elsewhere) CallSounds.play(CallSounds.Cue.CallEnded) }
                        if (waiting.value?.callId == e.callId) { waiting.value = null; if (!elsewhere) CallSounds.play(CallSounds.Cue.CallEnded) }
                        IncomingCallNotifier.cancel(app)
                    }
                    is EngineEventFfi.CallEnded -> if (session?.callId == e.callId) { CallSounds.play(CallSounds.Cue.CallEnded); finish(null, normalEnd = true) }
                    is EngineEventFfi.CallSoloKick -> if (session?.callId == e.callId) { finish(null); soloKicked.value = true }
                    is EngineEventFfi.CallAnsweredElsewhere -> {
                        val s = _state.value
                        if (s is State.Ringing && s.call.callId == e.callId) _state.value = State.Idle
                        if (waiting.value?.callId == e.callId) waiting.value = null
                        IncomingCallNotifier.cancel(app)
                    }
                    is EngineEventFfi.CallKeyChanged -> {
                        val s = _state.value
                        if (s is State.InCall && s.callId == e.callId) {
                            Core.engine.callKey(e.conversationId, e.callId)?.let { k -> s.room.setKey(decode(k.keyB64), k.ringIndex.toInt()) }
                            CallRejoin.save()
                        }
                    }
                    is EngineEventFfi.CallMediaState -> {
                        if (e.userId == Core.me && sourceMatches(e.channelId, e.callId)) {
                            serverMuted.value = e.serverMuted
                            val wasServerDeaf = serverDeafened.value
                            serverDeafened.value = e.serverDeafened
                            // Desktop localServerDeafen: a moderator deafen silences other people's MICROPHONES only (share audio
                            // and video keep playing) and is NOT a self-deafen; the mic is revoked by the token.
                            (_state.value as? State.InCall)?.room?.let { r ->
                                r.setServerDeafened(e.serverDeafened)
                                if (e.serverDeafened) scope.launch { r.setMic(false); report() }
                                else if (wasServerDeaf && !deafened.value && !wasMutedBeforeDeafen && !e.serverMuted && !listenOnly.value && !CallAudio.pttEnabled()) scope.launch { r.setMic(true); report() }
                            }
                        }
                    }
                    // calls-3 (owner: "End call for everyone does nothing"): the API's DELETE /huddles/calls/:cid only deletes the call
                    // row and fans out `huddle:call_destroyed` — it never closes the LiveKit room, so everyone stayed connected to a call
                    // that no longer existed. The call this phone is in vanishing from its Calls channel = it was ended: leave.
                    is EngineEventFfi.VoiceStateChanged -> checkHuddleEnded(e.channelId)
                    is EngineEventFfi.CallForceMove -> onForceMove(e.mv)
                    is EngineEventFfi.CallForceDisconnect -> {
                        val src = currentSource()
                        val inIt = (src is Source.Huddle && src.callId == e.callId) || (src is Source.Voice && src.channelId == e.channelId)
                        // No leave request: the server already removed us.
                        if (inIt) { CallBeta.noteEnd("kicked"); finish("${e.noticeTitle}: ${e.notice}") }
                    }
                    else -> {}
                }
            }
        }
    }

    /** When this phone's huddle call connected (ms): a call we just spawned may not be in the list yet. */
    @Volatile private var huddleConnectedAt = 0L
    /** When this phone's call page opened (elapsedRealtime ms; 0 = not in a call): the length the rate-the-app rule reads. */
    @Volatile private var inCallSince = 0L
    private var endCheck: Job? = null

    /**
     * calls-3: the huddle call we are in disappeared from its Calls channel (`huddle:call_destroyed`, "End call for everyone") — confirm
     * with the server (one GET; a stale or partial list must not throw anyone out) and leave with desktop's ROOM_DELETED words.
     */
    private fun checkHuddleEnded(channelId: String?) {
        val s = _state.value as? State.InCall ?: return
        val src = s.source as? Source.Huddle ?: return
        if (src.callId.isEmpty() || (channelId != null && channelId != src.huddleId)) return
        if (huddleConnectedAt == 0L || System.currentTimeMillis() - huddleConnectedAt < 4_000) return
        if (endCheck?.isActive == true) return
        endCheck = scope.launch {
            val gone = withContext(Dispatchers.IO) {
                if (Core.engine.huddleCalls(src.huddleId).any { it.callId == src.callId }) return@withContext false
                runCatching { Core.engine.huddleRefresh(src.huddleId) }.isSuccess && Core.engine.huddleCalls(src.huddleId).none { it.callId == src.callId }
            }
            if (gone && (currentSource() as? Source.Huddle)?.callId == src.callId) endedForEveryone(src.callId)
        }
    }

    /** The call [callId] was ended for everyone (by us — the call card — or by someone else): leave it, no leave request. */
    fun endedForEveryone(callId: String, byMe: Boolean = false) {
        if ((currentSource() as? Source.Huddle)?.callId != callId) return
        chat.cipherline.nativeapp.core.ClLog.i("CallManager", "call ended for everyone: leaving")
        CallBeta.noteEnd("remote") // desktop CallPane maps ROOM_DELETED to "remote"
        CallSounds.play(CallSounds.Cue.CallEnded)
        finish(if (byMe) null else "Call ended: This call no longer exists.", normalEnd = true)
    }

    private fun currentSource(): Source? = when (val s = _state.value) {
        is State.InCall -> s.source
        is State.Securing -> s.source
        else -> null
    }

    private fun sourceMatches(channelId: String, callId: String?): Boolean = when (val s = currentSource()) {
        is Source.Huddle -> callId == s.callId
        is Source.Voice -> channelId == s.channelId
        else -> false
    }

    /** The call this device is in, if any (for "Return" vs "Join", and the rail / Home). */
    fun activeSource(): Source? = currentSource()

    /** Call button in a DM / group header. Joins the live call if there is one (desktop Join Call). */
    fun start(conversationId: String, title: String, video: Boolean) = guardSwitch(title) {
        startedByMe = false
        launchCall(title, video) {
            val live = runCatching { Core.engine.conversationActiveCall(conversationId) }.getOrNull()
            if (live != null && live.active) Core.engine.callJoin(conversationId, live.callId)
            else { startedByMe = true; Core.engine.callStart(conversationId) }
        }
    }

    fun accept(call: IncomingCallFfi, title: String, video: Boolean = false) {
        startedByMe = false
        IncomingCallNotifier.cancel(app)
        if (_state.value is State.InCall || _state.value is State.Securing) {
            // "Leave Current Call?" (desktop Dashboard.tsx:16603) — only when that call is really live — then take the new one.
            guardSwitch(title) { waiting.value = null; launchCall(title, video) { Core.engine.callAccept(call.callId) } }
            return
        }
        launchCall(title, video) { Core.engine.callAccept(call.callId) }
    }

    fun decline(call: IncomingCallFfi) {
        IncomingCallNotifier.cancel(app)
        // Decline on the server too (core `call_decline`, iOS VoIP contract): this account's other devices stop ringing
        // (`call:declined_elsewhere`). The caller is NOT told about a decline (owner decision). Dismissed locally first so the
        // ring stops at once; a failed request only means the other devices ring out on their own.
        Core.engine.callDismiss(call.callId)
        scope.launch { runCatching { withContext(Dispatchers.IO) { Core.engine.callDecline(call.callId) } }.onFailure { chat.cipherline.nativeapp.core.ClLog.w("CallManager", "decline not sent", it) } }
        if (waiting.value?.callId == call.callId) { waiting.value = null; return }
        _state.value = State.Idle
    }

    // ── server calls ────────────────────────────────────────────────────────────────

    /** "+" / tap on a Calls channel: start a new call there and join it. */
    fun startHuddle(serverId: String?, huddleId: String, channelName: String) = guardSwitch(channelName) {
        launchServer(channelName, Source.Huddle(serverId, huddleId, "")) {
            val s = Core.engine.huddleSpawn(huddleId)
            ServerSession(Source.Huddle(s.serverId ?: serverId, s.huddleId, s.callId), s.callId, s.name.ifBlank { channelName }, s.livekitUrl, s.livekitToken, s.huddleId)
        }
    }

    /** Join a running call in a Calls channel. */
    fun joinHuddle(serverId: String?, huddleId: String, callId: String, title: String) {
        val cur = currentSource()
        if (cur is Source.Huddle && cur.callId == callId) { minimized.value = false; return }
        guardSwitch(title) {
            launchServer(title, Source.Huddle(serverId, huddleId, callId)) {
                val s = Core.engine.huddleJoin(callId)
                ServerSession(Source.Huddle(s.serverId ?: serverId, s.huddleId, s.callId), s.callId, s.name.ifBlank { title }, s.livekitUrl, s.livekitToken, s.huddleId)
            }
        }
    }

    /** Join a legacy voice channel. */
    fun joinVoice(serverId: String?, channelId: String, name: String) {
        val cur = currentSource()
        if (cur is Source.Voice && cur.channelId == channelId) { minimized.value = false; return }
        guardSwitch(name) {
            launchServer(name, Source.Voice(serverId, channelId, "")) {
                val s = Core.engine.voiceJoin(channelId)
                ServerSession(Source.Voice(serverId, channelId, s.sessionId), s.sessionId, name, s.livekitUrl, s.livekitToken, channelId)
            }
        }
    }

    /**
     * Already in a call: ask first (desktop "Leave Current Call?"), then leave it deliberately — but only when this phone really IS
     * in a live call (ghost-call-confirm). A state that nothing backs (a dead join attempt, an ended room) or whose call the server
     * says is over is torn down here and the new call just goes ahead; an unreachable server means "unknown", which still asks.
     */
    private fun guardSwitch(target: String, go: () -> Unit) {
        val s = _state.value
        if (s !is State.InCall && s !is State.Securing) { go(); return }
        if (!isBacked(s)) {
            chat.cipherline.nativeapp.core.ClLog.w("CallManager", "stale call state (${s::class.simpleName}) with nothing behind it: reset instead of asking")
            leaveServerCallQuietly(); finish(null); go(); return
        }
        scope.launch {
            val alive = withTimeoutOrNull(CallLiveness.SERVER_CHECK_MS) { serverAlive(s) }
            if (_state.value !== s) { guardSwitch(target, go); return@launch } // the call moved on while we looked: judge again
            if (CallLiveness.mustAsk(backed = true, serverAlive = alive)) switchPrompt.value = target to { leave(); go() }
            else {
                chat.cipherline.nativeapp.core.ClLog.w("CallManager", "the call this phone was 'in' is over on the server: reset instead of asking")
                finish(null); go()
            }
        }
    }

    /** Does anything real still back this state? Securing = its join attempt is running; in a call = the room is not over. */
    private fun isBacked(s: State): Boolean = when (s) {
        is State.Securing -> CallLiveness.backed(securing = true, attemptRunning = job?.isActive == true, roomEnded = false)
        is State.InCall -> CallLiveness.backed(securing = false, attemptRunning = true, roomEnded = s.room.phase.value == CallRoom.Phase.Ended)
        else -> false
    }

    /** What the server says about the call [s]: true running, false over, null cannot tell (voice channels, network trouble, just joined). */
    private suspend fun serverAlive(s: State): Boolean? {
        val inCall = s as? State.InCall ?: return null
        return withContext(Dispatchers.IO) {
            runCatching {
                when (val src = inCall.source) {
                    is Source.Dm -> CallLiveness.dmAlive(Core.engine.conversationActiveCall(src.conversationId)?.takeIf { it.active }?.callId, inCall.callId)
                    is Source.Huddle -> {
                        if (src.callId.isEmpty()) return@runCatching null
                        // The core's list is a cache a missed `huddle:call_destroyed` leaves stale: look again before believing it.
                        val refreshed = runCatching { Core.engine.huddleRefresh(src.huddleId) }.isSuccess
                        val listed = Core.engine.huddleCalls(src.huddleId).any { it.callId == src.callId }
                        val ago = if (huddleConnectedAt == 0L) Long.MAX_VALUE else System.currentTimeMillis() - huddleConnectedAt
                        CallLiveness.huddleAlive(refreshed, listed, ago)
                    }
                    is Source.Voice -> null
                }
            }.getOrNull()
        }
    }

    /** The media never connected: leave a server call again (not deliberate) so we are not a ghost
     *  in its roster ("Return" for a call this phone is not in). A DM call is left to time out. */
    private fun leaveServerCallQuietly() {
        when (val src = currentSource()) {
            is Source.Huddle -> if (src.callId.isNotEmpty()) scope.launch { runCatching { Core.engine.huddleLeave(src.callId, false) } }
            is Source.Voice -> scope.launch { runCatching { Core.engine.voiceLeave(src.channelId) } }
            else -> {}
        }
    }

    /** The id the core knows the current call by (call id / voice CHANNEL id), or null when there is nothing to leave yet. */
    private fun endIdOf(src: Source?): String? = when (src) {
        is Source.Huddle -> src.callId.ifEmpty { null }
        is Source.Voice -> CallEndPlan.coreId(src, "")
        is Source.Dm -> session?.callId
        null -> null
    }

    /**
     * The person leaves (or a surface acts for them: the Leave button, the ongoing-call notification, PiP, headset). The request
     * goes out only for a call THIS device is in right now ([CallEndPlan]; the core refuses a stale leave too), exactly once.
     */
    fun leave() {
        val s = _state.value
        CallBeta.noteEnd("user")
        // Desktop SidebarConference.handleLeave: the leaver hears the leave cue too (the room's roster watcher dies with the room, so it cannot).
        if (s is State.InCall) CallSounds.play(CallSounds.Cue.Leave)
        val src = currentSource()
        val id = endIdOf(src)
        val plan = CallEndPlan.plan(CallEndPlan.Cause.UserLeave, id != null && runCatching { Core.engine.callIn(id) }.getOrDefault(false))
        if (plan.sendLeave && id != null) when (src) {
            is Source.Huddle -> scope.launch { runCatching { Core.engine.huddleLeave(id, true) } }
            is Source.Voice -> scope.launch { runCatching { Core.engine.voiceLeave(id) } }
            else -> {
                val count = if (s is State.InCall) s.room.tiles.value.size else 1
                scope.launch { runCatching { Core.engine.callHangUp(id, count.toUInt()) } }
            }
        }
        finish(null, normalEnd = true)
    }

    /**
     * LiveKit ended the room by itself (we did not leave). `DUPLICATE_IDENTITY` = another device of the account joined this call:
     * close LOCALLY and quietly — no leave / end request (it would kick the device that took over), no rejoin offer (one tap from
     * kicking it back), no error. Every other reason keeps the old behaviour: a lost connection with the rejoin banner.
     */
    private fun onRoomEnded(room: CallRoom) {
        val s = _state.value as? State.InCall ?: return
        if (s.room !== room) return
        val id = CallEndPlan.coreId(s.source, s.callId)
        val cause = CallEndPlan.causeOfLiveKitReason(room.disconnectReason)
        val plan = CallEndPlan.plan(cause, inCall = true) // the UI is in this room: tear it down whatever the core's view
        if (!plan.offerRejoin) {
            chat.cipherline.nativeapp.core.ClLog.i("CallManager", "taken over by another device (DUPLICATE_IDENTITY): closing locally, no leave")
            runCatching { Core.engine.callLeaveLocally(id) }
            CallBeta.noteEnd("remote") // desktop noteBetaDisconnect: DUPLICATE_IDENTITY counts as a remote end
            finish(plan.notice)
            return
        }
        finish(null, dropped = true)
    }

    fun clearNotice() { _notice.value = null }

    /**
     * calls-ux-2 (owner B4: "joining server calls stopped working randomly"): a join that fails is never just a toast that can be
     * missed — the call overlay shows this until answered, with desktop's wording and a Retry that runs the same join again.
     * State is already back to Idle when it is shown (a failed join leaves nothing behind for the next one to trip over).
     */
    data class JoinFailure(val message: String, val retry: (() -> Unit)?, val waitingForKey: Boolean = false)
    val joinFailure = MutableStateFlow<JoinFailure?>(null)
    fun dismissJoinFailure() { joinFailure.value = null }
    /** A one-line in-call notice (desktop toast), e.g. the solo-inactivity countdown. */
    fun announce(msg: String) { _notice.value = msg }

    /** lane annotation: in-call annotation for this room. Server channels ask ANNOTATE (desktop SidebarConference); DM / group always may ask. */
    private suspend fun startAnnotation(room: CallRoom, source: Source) {
        val (server, channel) = when (source) {
            is Source.Huddle -> source.serverId to source.huddleId
            is Source.Voice -> source.serverId to source.channelId
            else -> null to null
        }
        val can = if (server != null && channel != null) withContext(Dispatchers.IO) { runCatching { Core.engine.annotCanRequestIn(server, channel) }.getOrDefault(true) } else true
        chat.cipherline.nativeapp.calls.annotation.AnnotationTransport.start(room, app, can)
    }

    // ── media controls (reported to the server so everyone's roster shows them) ────

    fun setMic(on: Boolean, cue: Boolean = true) {
        val s = _state.value as? State.InCall ?: return
        if (on && serverMuted.value) return
        if (on && listenOnly.value) return
        if (on && deafened.value) { if (!serverDeafened.value) setDeafened(false); return }
        if (cue) CallSounds.play(if (on) CallSounds.Cue.Unmute else CallSounds.Cue.Mute)
        scope.launch { try { s.room.setMic(on) } catch (t: Throwable) { CallBeta.deviceFailed("mic", t); throw t }; report() }
    }

    fun setCamera(on: Boolean) {
        val s = _state.value as? State.InCall ?: return
        CallSounds.play(if (on) CallSounds.Cue.CameraOn else CallSounds.Cue.CameraOff)
        s.room.resetCameraRetries() // a deliberate tap always gets a fresh capturer and a fresh restart budget
        scope.launch { runCatching { s.room.setCamera(on) }.onFailure { CallBeta.deviceFailed("camera", it) }; report() }
    }

    /**
     * calls-3: the call's foreground service carries the CAMERA type whenever the camera is on. It used to be decided once, at the
     * start: a call started audio-only ran with MICROPHONE alone, and Android 14+ takes the camera away from such an app as soon as
     * it is not on top (PiP, home, screen lock) — the picture stopped. Re-starting the service updates its types (allowed: the
     * camera is only turned on from the visible call page).
     */
    fun cameraChanged(on: Boolean) {
        val s = _state.value as? State.InCall ?: return
        CallService.start(app, s.title, camera = on)
    }

    /** Deafen = hear nobody AND send nothing (desktop: a deafened mic is silenced). */
    fun setDeafened(on: Boolean) {
        val s = _state.value as? State.InCall ?: return
        if (!on && serverDeafened.value) return
        // Desktop toggleDeafen: remember whether the mic was already off, and only turn it back on at undeafen if it was not.
        if (on && !deafened.value) wasMutedBeforeDeafen = !s.room.micOn.value
        deafened.value = on
        CallSounds.play(if (on) CallSounds.Cue.Deafen else CallSounds.Cue.Undeafen)
        scope.launch {
            s.room.setDeafened(on)
            if (on) s.room.setMic(false) else if (!wasMutedBeforeDeafen && !serverMuted.value && !listenOnly.value && !CallAudio.pttEnabled()) s.room.setMic(true)
            report()
        }
    }

    // ── screen share (V7) ───────────────────────────────────────────────────────────

    /** The call is secured (its key is installed): the only state in which sharing may start. */
    fun hasKeyForShare(): Boolean = (_state.value as? State.InCall)?.room?.hasKey() == true

    /** [consent] = the MediaProjection permission result. Fails closed without the call key. */
    fun startScreenShare(consent: android.content.Intent, withAudio: Boolean, quality: ShareQuality) {
        val s = _state.value as? State.InCall ?: return
        if (!s.room.hasKey()) { _notice.value = "Can't share until the call is secured."; return }
        scope.launch {
            runCatching { s.room.setScreenShare(true, consent, withAudio, quality, onSystemStop = { stopScreenShare() }) }
                .onFailure { chat.cipherline.nativeapp.core.ClLog.w("CallManager", "screen share failed", it); _notice.value = "Couldn’t start screen sharing."; runCatching { s.room.setScreenShare(false) } }
            report()
        }
    }

    fun stopScreenShare() {
        val s = _state.value as? State.InCall ?: return
        scope.launch { runCatching { s.room.setScreenShare(false) }; report() }
    }

    private fun report() {
        val s = _state.value as? State.InCall ?: return
        val muted = !s.room.micOn.value
        val cam = s.room.cameraOn.value
        val share = s.room.screenOn.value
        val deaf = deafened.value
        scope.launch(Dispatchers.IO) {
            when (val src = s.source) {
                is Source.Huddle -> Core.engine.callReportMedia(null, src.callId, cam, share, muted, deaf)
                is Source.Voice -> Core.engine.callReportMedia(src.channelId, null, cam, share, muted, deaf)
                is Source.Dm -> {}
            }
        }
    }

    // ── rejoin (L14) ────────────────────────────────────────────────────────────────

    /** "Rejoin" on the banner: the same entry as a fresh join, with the persisted DM key put back first. */
    fun rejoin(d: uniffi.cl_ffi.CallRejoinFfi) {
        startedByMe = false
        when (d.kind) {
            "dm" -> {
                val conv = d.conversationId ?: return
                d.callKeyB64?.let { Core.engine.rejoinAdoptKey(conv, d.sessionId, it) }
                guardSwitch(d.title) { launchCall(d.title, false) { Core.engine.callJoin(conv, d.sessionId) } }
            }
            "voice" -> d.channelId?.let { joinVoice(null, it, d.title) }
            "huddle" -> d.channelId?.let { joinHuddle(null, it, d.sessionId, d.title) }
        }
    }

    /** The descriptor of what this device is in right now (null while keyless / idle). */
    internal fun rejoinSnapshot(): uniffi.cl_ffi.CallRejoinFfi? {
        val s = _state.value as? State.InCall ?: return null
        val now = System.currentTimeMillis()
        return when (val src = s.source) {
            is Source.Dm -> {
                val key = Core.engine.callKey(src.conversationId, s.callId)?.keyB64 ?: return null
                uniffi.cl_ffi.CallRejoinFfi("dm", s.callId, src.conversationId, null, s.title, key, now, now)
            }
            is Source.Voice -> uniffi.cl_ffi.CallRejoinFfi("voice", s.callId, null, src.channelId, s.title, null, now, now)
            is Source.Huddle -> uniffi.cl_ffi.CallRejoinFfi("huddle", s.callId, null, src.huddleId, s.title, null, now, now)
        }
    }

    /**
     * Desktop describeCallJoinFailure: what the person is told when a join / start fails. The core hands over the
     * server's own words, so the status is read from them (429 / 403 / 404 / 410 / 409) and mapped to desktop's copy.
     * [kind]: voice, huddle-spawn, huddle-join, dm-start, dm-join.
     */
    fun joinFailureMessage(err: Throwable, kind: String): String? {
        CallBeta.joinFailed("rest", kind, CallBeta.reasonOf(err))
        val m = (err.message ?: "").lowercase()
        return when {
            "426" in m || "update required" in m || "upgrade" in m && "version" in m -> err.message
            // call-key-ios: the core refused to start because the call's key could not be sent (it reached nobody else, or a verified
            // contact's safety number changed): its own words say why, not "check your network".
            kind == "dm-start" && ("encryption key" in m || "safety number" in m) -> err.message
            "too many" in m || "429" in m || "throttl" in m || "slow down" in m -> {
                val secs = Regex("(\\d+)\\s*s").find(m)?.groupValues?.get(1)?.toIntOrNull()?.coerceIn(1, 60) ?: 10
                cooldownUntil = System.currentTimeMillis() + secs * 1000L
                "Slow down — too many call attempts, try again in ${secs}s."
            }
            "already" in m && "answered" in m || "409" in m -> "This call was already joined from your other device."
            "start_calls" in m || "missing_permission" in m && kind != "voice" && kind != "huddle-join" -> "Can't start a call — you don't have permission to start calls here. You can still join a call someone else has started."
            "403" in m || "permission" in m || "forbidden" in m -> if (kind == "voice") "You don't have permission to join this voice channel." else "You don't have permission to join this call."
            "404" in m || "410" in m || "not found" in m || "has ended" in m || "ended" in m -> "That call has ended."
            else -> when (kind) {
                "voice" -> "Couldn't join the voice channel — check your network and try again."
                "huddle-spawn", "dm-start" -> "Couldn't start the call — check your network and try again."
                "huddle-join" -> "Couldn't join the call — check your network and try again."
                else -> "Cannot connect. The call might have ended."
            }
        }
    }

    /** Non-null = a recent 429 is still cooling down: refuse the tap with desktop's words. */
    private fun cooldownNotice(): String? {
        val left = ((cooldownUntil - System.currentTimeMillis()) / 1000).toInt() + 1
        return if (left > 0 && cooldownUntil > 0) "Slow down — too many call attempts, try again in ${left}s." else null
    }

    private fun applyJoinIntent(room: CallRoom) {
        if (joinDeafened.value) setDeafened(true)
        else if (joinMuted.value && room.micOn.value) setMic(false, cue = false)
    }

    /**
     * Desktop Dashboard hydrate ("This call ended while your device was asleep"): on coming back to the app inside a call,
     * the server is asked whether it is still running; a call that ended meanwhile is torn down with that toast.
     */
    fun checkStaleOnResume() {
        val s = _state.value
        if ((s is State.Securing || s is State.InCall) && !isBacked(s)) { finish(null); return }
        if (s !is State.InCall) return
        scope.launch {
            val alive = serverAlive(s)
            if (alive == false && _state.value === s) finish("This call ended while your device was asleep.")
        }
    }

    // ── internals ───────────────────────────────────────────────────────────────────

    private data class ServerSession(val source: Source, val roomId: String, val title: String, val url: String, val token: String, val keyChannel: String)

    private fun launchServer(title: String, pending: Source, rest: suspend () -> ServerSession) {
        if (_state.value is State.InCall || _state.value is State.Securing) return
        cooldownNotice()?.let { _notice.value = it; return }
        val kind = when { pending is Source.Voice -> "voice"; (pending as? Source.Huddle)?.callId.isNullOrEmpty() -> "huddle-spawn"; else -> "huddle-join" }
        _state.value = State.Securing(title, stalled = false, source = pending)
        minimized.value = false
        refreshPaid()
        MainSafeSettings.warm("voice.push_to_talk", "voice.speaker_volume", "voice.normalize_incoming_volume", "voice.incoming_video_mode", "notif.sounds_enabled", "notif.ring_volume", "notif.master_volume", "call.play_entrance_sounds")
        joinFailure.value = null
        val retry = { launchServer(title, pending, rest) }
        job = scope.launch {
            // B4: every stage is bounded. REST join: 20 s (the HTTP client's own 15 s timeout + one retry's worth).
            val s = runCatching { kotlinx.coroutines.withTimeout(REST_JOIN_MS) { rest() } }.getOrElse { err ->
                // Cancelled (Cancel / leave) means a newer attempt may already own the state: touch nothing.
                if (!isActive) return@launch
                chat.cipherline.nativeapp.core.ClLog.w("CallManager", "server join failed ($kind): ${err.message}")
                val msg = joinFailureMessage(err, kind)
                _state.value = State.Idle
                if (msg != null) chat.cipherline.nativeapp.ui.ReviewPrompt.noteError()
                if (msg != null) joinFailure.value = JoinFailure(msg, retry = if (cooldownUntil > System.currentTimeMillis()) null else retry)
                return@launch
            }
            // Anything unexpected past this point (a foreground-service start refused, a bad key…) used to kill the coroutine and leave
            // the "Securing call…" spinner up for good, with every new tap a no-op. Now it ends the attempt and says so.
            runCatching { enterServerRoom(s, retry) }.onFailure { e ->
                if (e is kotlinx.coroutines.CancellationException) throw e
                chat.cipherline.nativeapp.core.ClLog.w("CallManager", "server call setup failed", e)
                CallBeta.joinFailed("setup", kind, CallBeta.reasonOf(e)); CallBeta.noteEnd("error")
                leaveServerCallQuietly(); finish(null)
                chat.cipherline.nativeapp.ui.ReviewPrompt.noteError()
                joinFailure.value = JoinFailure("Couldn't join the call — check your network and try again.", retry)
            }
        }
    }

    private suspend fun enterServerRoom(s: ServerSession, retry: (() -> Unit)? = null) {
        _state.value = State.Securing(s.title, false, s.source)
        runCatching { Core.engine.refreshEntitlements() }
        // Fail closed: wait for the channel-derived key; `stalled` only changes the words.
        val since = System.currentTimeMillis()
        var key: CallKeyFfi? = null
        var askedAt = 0L
        val blockKey = devFlag("dev.call_fault_key") // DEV builds only: pretend the key never arrives (fault injection)
        while (key == null) {
            val gate = withContext(Dispatchers.IO) { Core.engine.voiceKeyGate(s.keyChannel, since) }
            if (gate.connect && !blockKey) key = gate.key
            else {
                _state.value = State.Securing(s.title, gate.stalled || blockKey && System.currentTimeMillis() - since > KEY_WAIT_NOTICE_MS, s.source)
                val waited = System.currentTimeMillis() - since
                // B4 (owner: an endless spinner): a channel key that never reaches this phone used to mean "Securing call…" for ever.
                // At 20 s (desktop CALL_KEY_STALL_MS) say so, still fail closed, with Retry / Cancel; at 60 s give up by itself.
                if (askedAt == 0L && waited > KEY_WAIT_NOTICE_MS) {
                    askedAt = System.currentTimeMillis()
                    joinFailure.value = JoinFailure("This call can't be secured yet — its encryption key hasn't reached this phone. It only connects once it's end-to-end encrypted.", retry = retry, waitingForKey = true)
                }
                if (waited > KEY_WAIT_GIVE_UP_MS) {
                    CallBeta.joinFailed("key_wait", if (s.source is Source.Voice) "voice" else "huddle", "key_timeout"); CallBeta.noteEnd("error")
                    leaveServerCallQuietly(); finish(null)
                    joinFailure.value = JoinFailure("Couldn't secure the call — its encryption key never reached this phone. Try again, or ask someone in the call to stay in it while you join.", retry)
                    return
                }
                delay(500)
            }
        }
        if (joinFailure.value?.waitingForKey == true) joinFailure.value = null
        val room = CallRoom(app)
        room.setKey(decode(key.keyB64), key.ringIndex.toInt())
        CallService.start(app, s.title, camera = false)
        deafened.value = false; serverMuted.value = false; serverDeafened.value = false
        // Listen-only: the channel denies SPEAK or the token carries no mic grant (desktop
        // publishGrants): join without publishing the mic, or LiveKit fails the whole join.
        val serverId = (s.source as? Source.Huddle)?.serverId ?: (s.source as? Source.Voice)?.serverId
        val canSpeak = serverId?.let { withContext(Dispatchers.IO) { runCatching { Core.engine.callsChannelInfo(it, s.keyChannel)?.canSpeak }.getOrNull() } } ?: true
        listenOnly.value = !canSpeak || !LiveKitGrant.micAllowed(s.token)
        _state.value = State.InCall(room, s.title, s.roomId, s.source)
        huddleConnectedAt = System.currentTimeMillis()
        inCallSince = android.os.SystemClock.elapsedRealtime()
        // LiveKit connect: 15 s, desktop CONNECT_TIMEOUT_MS. DEV builds can fake an unreachable media server (fault injection).
        runCatching {
            kotlinx.coroutines.withTimeout(CONNECT_MS) {
                if (devFlag("dev.call_fault_connect")) room.connect("ws://${CallRoom.FAULT_HOST}:7880", s.token, false, publishMic = !listenOnly.value)
                else room.connect(s.url, s.token, false, publishMic = !listenOnly.value)
            }
        }.onFailure {
            chat.cipherline.nativeapp.core.ClLog.w("CallManager", "server call connect failed: ${it.message}")
            leaveServerCallQuietly()
            CallBeta.joinFailed("connect", "voice", CallBeta.reasonOf(it)); CallBeta.noteEnd("error")
            finish(null)
            joinFailure.value = JoinFailure(CONNECT_FAILED, retry)
            return
        }
        applyJoinIntent(room)
        report()
        CallCues.watch(scope, room, outgoing = false)
        CallRejoin.begin(scope)
        CallPersonalization.watch(room, scope)
        EntranceTransport.start(room, scope)
        startAnnotation(room, s.source) // lane annotation
        watchRoomPhase(room)
        // Rotation on a live call: a higher channel epoch means a new room key; swap it without
        // reconnecting (desktop polls every 2 s, CALLS_KEY_POLL_MS).
        scope.launch {
            var epoch = key.epoch
            while ((_state.value as? State.InCall)?.room === room) {
                delay(2_000)
                val g = withContext(Dispatchers.IO) { Core.engine.voiceKeyGate(s.keyChannel, null) }
                val k = g.key
                if (g.connect && k != null && k.epoch != epoch) { room.setKey(decode(k.keyB64), k.ringIndex.toInt()); epoch = k.epoch }
            }
        }
    }

    private fun onForceMove(mv: uniffi.cl_ffi.ForceMoveFfi) {
        val s = _state.value
        val src = currentSource()
        if (src !is Source.Huddle && src !is Source.Voice) return
        val dest0 = Source.Huddle(mv.serverId ?: (src as? Source.Huddle)?.serverId, mv.huddleId, mv.callId)
        _state.value = State.Securing(mv.callName.ifBlank { "Call" }, false, dest0)
        // Leave the source room ourselves, WITHOUT a leave request (the server already moved us).
        if (s is State.InCall) s.room.leave()
        job?.cancel()
        mv.notice?.let { _notice.value = it }
        CallSounds.play(CallSounds.Cue.CallMoved)
        val dest = Source.Huddle(mv.serverId ?: (src as? Source.Huddle)?.serverId, mv.huddleId, mv.callId)
        job = scope.launch {
            // Like launchServer: anything unexpected ends the attempt instead of leaving "Securing…" up for good.
            runCatching { enterServerRoom(ServerSession(dest, mv.callId, mv.callName.ifBlank { "Call" }, mv.livekitUrl, mv.livekitToken, mv.huddleId)) }.onFailure { e ->
                if (e is kotlinx.coroutines.CancellationException) throw e
                chat.cipherline.nativeapp.core.ClLog.w("CallManager", "moved-call setup failed", e)
                CallBeta.joinFailed("setup", "huddle-join", CallBeta.reasonOf(e)); CallBeta.noteEnd("error")
                leaveServerCallQuietly(); finish(null)
                joinFailure.value = JoinFailure("Couldn't join the call — check your network and try again.", null)
            }
        }
    }

    private fun launchCall(title: String, video: Boolean, rest: suspend () -> CallSessionFfi) {
        if (_state.value is State.InCall || _state.value is State.Securing) return
        cooldownNotice()?.let { _notice.value = it; return }
        _state.value = State.Securing(title, stalled = false)
        minimized.value = false
        refreshPaid()
        job = scope.launch { try {
            val s = runCatching { kotlinx.coroutines.withTimeout(REST_JOIN_MS) { rest() } }.getOrElse { err ->
                if (!isActive) return@launch // cancelled: a newer attempt may own the state now
                joinFailureMessage(err, if (startedByMe) "dm-start" else "dm-join")?.let { _notice.value = it }
                _state.value = State.Idle
                return@launch
            }
            session = s
            // The phone's paid/free flag is only cached by this call; nothing else refreshes it (UX only,
            // the LiveKit token is what enforces it).
            runCatching { Core.engine.refreshEntitlements() }
            val src = Source.Dm(s.conversationId)
            _state.value = State.Securing(title, false, src)
            // Fail closed: wait for the key; `stalled` only changes the words, never connects.
            val since = System.currentTimeMillis()
            var key = s.key
            while (key == null) {
                val gate = withContext(Dispatchers.IO) { Core.engine.callKeyGate(s.conversationId, s.callId, since) }
                if (gate.connect) key = gate.key
                else {
                    _state.value = State.Securing(title, gate.stalled, src)
                    // B4: bounded like server calls — give up after 60 s with a reason (fail closed: never connect without a key).
                    if (System.currentTimeMillis() - since > KEY_WAIT_GIVE_UP_MS) {
                        CallBeta.joinFailed("key_wait", "dm", "key_timeout"); CallBeta.noteEnd("error")
                        finish(null)
                        joinFailure.value = JoinFailure("Couldn't secure the call — its encryption key never reached this phone. Try calling again.", null)
                        return@launch
                    }
                    delay(500)
                }
            }
            val room = CallRoom(app)
            room.setKey(decode(key.keyB64), key.ringIndex.toInt())
            CallService.start(app, title, camera = video)
            deafened.value = false
            listenOnly.value = !LiveKitGrant.micAllowed(s.livekitToken)
            _state.value = State.InCall(room, title, s.callId, src)
            inCallSince = android.os.SystemClock.elapsedRealtime()
            runCatching { kotlinx.coroutines.withTimeout(CONNECT_MS) { room.connect(s.livekitUrl, s.livekitToken, video, publishMic = !listenOnly.value) } }.onFailure {
                chat.cipherline.nativeapp.core.ClLog.w("CallManager", "connect failed", it)
                leaveServerCallQuietly()
                CallBeta.joinFailed("connect", "dm", CallBeta.reasonOf(it)); CallBeta.noteEnd("error")
                finish(null)
                joinFailure.value = JoinFailure(CONNECT_FAILED, null)
                return@launch
            }
            applyJoinIntent(room)
            CallCues.watch(this, room, outgoing = startedByMe)
            CallRejoin.begin(scope)
            CallPersonalization.watch(room, this)
            EntranceTransport.start(room, this)
            startAnnotation(room, src) // lane annotation
            // Keep the core's view of the room current (key sharing / rotation run off it).
            launch {
                room.tiles.collect { val connected = room.phase.value == CallRoom.Phase.Connected; val ids = room.participantUserIds(); withContext(Dispatchers.IO) { Core.engine.callRoomState(s.callId, connected, ids) } }
            }
            watchRoomPhase(room)
            // Media that never decrypts: tell the core (it re-requests the key; rate-limited).
            launch {
                while (true) {
                    delay(5_000)
                    val remotes = room.tiles.value.filter { !it.isLocal }
                    if (remotes.isNotEmpty() && remotes.none { it.encrypted }) withContext(Dispatchers.IO) { Core.engine.callDecryptFailed(s.callId) }
                }
            }
        } catch (e: Throwable) {
            // Anything unexpected after the REST step (key gate, foreground-service start refused, a bad key…) used to leave the call
            // state set for good, so every later join asked "Leave Current Call?". It ends the attempt and says so (twin of launchServer).
            if (e is kotlinx.coroutines.CancellationException) throw e
            chat.cipherline.nativeapp.core.ClLog.w("CallManager", "call setup failed", e)
            CallBeta.joinFailed("setup", "dm", CallBeta.reasonOf(e)); CallBeta.noteEnd("error")
            finish(null)
            joinFailure.value = JoinFailure("Couldn't join the call — check your network and try again.", null)
        } }
    }

    private val KEY_WAIT_NOTICE_MS = 20_000L
    private val KEY_WAIT_GIVE_UP_MS = 60_000L
    private val REST_JOIN_MS = 20_000L
    private val CONNECT_MS = 15_000L
    /** Desktop CallPane's connect-timeout copy, for any LiveKit connect failure (the SDK often gives up before our 15 s bound). */
    private const val CONNECT_FAILED = "Couldn't connect — check your network and try again. If you're on a restrictive network (corporate/hotel Wi-Fi, some VPNs), it may be blocking the call's connection."
    /** Dev-only fault switches (dev API builds; never on a real build). */
    private fun devFlag(key: String) = chat.cipherline.nativeapp.BuildConfig.IS_DEV && runCatching { chat.cipherline.nativeapp.core.Core.engine.setting(key) }.getOrNull() == "true" // direct read: MainSafeSettings answers null on a main-thread cache miss

    private fun finish(notice: String?, dropped: Boolean = false, normalEnd: Boolean = false) {
        val s = _state.value
        // Rate-the-app (ui/ReviewPrompt.kt): only a call that was really up and ended the normal way is a "good moment"; the core decides if it is long enough.
        val callSecs = if (s is State.InCall && inCallSince != 0L) (android.os.SystemClock.elapsedRealtime() - inCallSince) / 1000 else -1L
        // Whatever below throws, the state still ends at Idle (the `finally`): a teardown step that fails must never leave the phone
        // "in a call" that no longer exists.
        try {
            // A connection that was lost (not a Leave, not the call ending) keeps its rejoin record and
            // offers the banner at once; every other way out deletes it (desktop callRejoinStore).
            runCatching { if (dropped && s is State.InCall) { CallBeta.noteEnd("dropped"); CallRejoin.lost(s.title) } else CallRejoin.end() }
            if (s is State.InCall) runCatching { s.room.leave() }
            session?.let { runCatching { Core.engine.callRoomState(it.callId, false, emptyList()) } }
            session = null
            huddleConnectedAt = 0L
            job?.cancel(); job = null
            runCatching { CallService.stop(app) }
            if (notice != null) _notice.value = notice
        } finally {
            minimized.value = false
            deafened.value = false
            joinMuted.value = false; joinDeafened.value = false
            listenOnly.value = false
            inCallSince = 0L
            _state.value = State.Idle
        }
        if (normalEnd && !dropped && callSecs >= 0) chat.cipherline.nativeapp.ui.ReviewPrompt.afterCall(callSecs, true)
    }

    /**
     * The room's end is the call's end ([onRoomEnded]); and a room that sits in "Reconnecting" for [CallLiveness.RECONNECT_GRACE_MS]
     * has lost its connection for good even if LiveKit never says so (a phone that slept through the call): treated as dropped, so the
     * state cannot stay "in a call" with nothing behind it.
     */
    private fun watchRoomPhase(room: CallRoom) {
        scope.launch {
            var reconnectWatch: Job? = null // per room: an old room's last emission must not cancel the new room's watch
            room.phase.collect { p ->
                reconnectWatch?.cancel(); reconnectWatch = null
                when (p) {
                    CallRoom.Phase.Ended -> onRoomEnded(room)
                    CallRoom.Phase.Reconnecting -> reconnectWatch = scope.launch {
                        delay(CallLiveness.RECONNECT_GRACE_MS)
                        val cur = _state.value as? State.InCall
                        if (cur != null && cur.room === room && room.phase.value == CallRoom.Phase.Reconnecting) {
                            chat.cipherline.nativeapp.core.ClLog.w("CallManager", "room stuck reconnecting: treating the call as dropped")
                            finish(null, dropped = true)
                        }
                    }
                    else -> {}
                }
            }
        }
    }

    private fun decode(b64: String): ByteArray = Base64.decode(b64, Base64.DEFAULT)
}

/** The LiveKit token's publish grant (desktop `publishGrants`): read-only, the server signed it. */
object LiveKitGrant {
    /** False only when the token says the mic may not be published. Unreadable = true (the
     *  server still enforces it; we only avoid a doomed publish). */
    fun micAllowed(token: String): Boolean = runCatching {
        val part = token.split('.')[1]
        val json = org.json.JSONObject(String(Base64.decode(part, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)))
        val v = json.optJSONObject("video") ?: return true
        if (v.has("canPublish") && !v.optBoolean("canPublish", true)) return false
        // Absent or empty = every source (LiveKit grant semantics).
        val src = v.optJSONArray("canPublishSources")?.takeIf { it.length() > 0 } ?: return true
        (0 until src.length()).any { src.optString(it).equals("microphone", true) }
    }.getOrDefault(true)
}
