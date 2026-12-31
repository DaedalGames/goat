package si.goat.mobile.features.liveview.remotebrowser

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import si.goat.mobile.R
import si.goat.mobile.core.models.HostScopedThreadId
import si.goat.mobile.designsystem.components.GoatPrimaryButton
import si.goat.mobile.designsystem.theme.GoatTheme
import si.goat.mobile.features.liveview.overlay.Wave11FText
import si.goat.mobile.features.liveview.overlay.resolve
import si.goat.mobile.navigation.GoatThreadRef

/** Where a step stands that only a person can do. */
data class RemoteBrowserStep(
    val isOpen: Boolean,
    /** The person has taken the step over, nothing is on its way, and the computer can hear that it is done. */
    val canFinish: Boolean,
)

/** A step to do in a tab of [thread]. The thread's card hands it to the browser view that it opens. Main thread. */
class RemoteBrowserHandoff(
    val thread: GoatThreadRef,
    val tabId: String?,
    val step: Flow<RemoteBrowserStep>,
    private val takeOver: suspend (RemoteBrowserHandoff) -> Unit,
    /** Tells the agent to go on. Returns whether the computer accepted it. */
    private val complete: suspend (RemoteBrowserHandoff) -> Boolean,
) {
    var error by mutableStateOf<Wave11FText?>(null)
    var isFinishing by mutableStateOf(false)
        private set
    var isDone by mutableStateOf(false)
        private set
    /** The person has been on the tab of the step. Another one can come up when it closes, as after a sign-in. */
    var wasOnTab by mutableStateOf(false)
        private set
    private var isTakenOver = false

    suspend fun start() {
        if (isTakenOver) return
        isTakenOver = true
        takeOver(this)
    }

    fun shows(browser: RemoteBrowserUiState) {
        if (browser.frame != null && browser.unavailableReason == null && (tabId == null || browser.selectedTabId == tabId)) wasOnTab = true
    }

    /** Gives back control first: the agent cannot use the tab while this phone controls it. */
    suspend fun finish(browser: RemoteBrowserViewModel) {
        if (isFinishing || !step.first().canFinish) return
        isFinishing = true
        browser.setHandingBack(true)
        error = null
        try {
            if (!browser.handBackControl()) error = Wave11FText.Res(R.string.w11f_remote_could_not_release_control)
            // Someone can have answered it on another device in the meantime.
            else if (step.first().canFinish) isDone = complete(this)
        } finally {
            browser.setHandingBack(false)
            isFinishing = false
        }
    }
}

private const val RELEASE_WAIT_MS = 5_000L

/** Returns whether this phone holds no control any more. */
private suspend fun RemoteBrowserViewModel.handBackControl(): Boolean {
    val now = uiState.value
    if (now.hasControlLease || now.takeInFlight || now.addressOpening) releaseControl() else cancelAndReleaseControl()
    // Takes and releases of a page run in turn. After this one, also a take that a change of the tab gave up is settled.
    val target = RemoteBrowserControlTarget(now.control.threadId, now.control.surface)
    val settled = controlQueue.enqueue(target) { controlQueue.reconcileInLockedSlot(target, overrideClient = null) }
    return withTimeoutOrNull(RELEASE_WAIT_MS) { settled.await() } == RemoteBrowserReconcileOutcome.Ok
}

/** Hands a step from its card to the browser view that the card opens. A route carries plain data only. Main thread. */
object RemoteBrowserHandoffs {
    private var next: RemoteBrowserHandoff? = null

    fun offer(handoff: RemoteBrowserHandoff) {
        next = handoff
    }

    /** The step for the view of [tabId] in [threadKey], once. A view opened in another way has none. */
    fun take(threadKey: String, tabId: String?): RemoteBrowserHandoff? {
        val offered = next
        next = null
        return offered?.takeIf {
            it.tabId == tabId && (threadKey == it.thread.threadId || threadKey == HostScopedThreadId.format(it.thread.environmentId, it.thread.threadId))
        }
    }
}

/** Keeps the step as long as the page is on the navigation stack. */
internal class RemoteBrowserHandoffHolder(val handoff: RemoteBrowserHandoff?) : ViewModel() {
    fun start() { viewModelScope.launch { handoff?.start() } }

    fun finish(browser: RemoteBrowserViewModel) { viewModelScope.launch { handoff?.finish(browser) } }
}

/** Under the browser view while a step is open: tells the agent to go on, then leaves. */
@Composable
internal fun RemoteBrowserHandoffBar(handoff: RemoteBrowserHandoff, browser: RemoteBrowserUiState, onDone: () -> Unit, onLeave: () -> Unit) {
    val step = handoff.step.collectAsStateWithLifecycle(initialValue = null).value
    LaunchedEffect(handoff, browser) { handoff.shows(browser) }
    LaunchedEffect(handoff.isDone) { if (handoff.isDone) onLeave() }
    // What went wrong stays also when the step is gone, for one that someone else has answered.
    if (step?.isOpen != true && handoff.error == null) return
    val colors = GoatTheme.colors
    Column(
        modifier = Modifier.fillMaxWidth().background(colors.card).padding(horizontal = 12.dp).padding(bottom = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        handoff.error?.let {
            Text(it.resolve(), style = GoatTheme.type.caption, color = colors.danger, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
        }
        if (step?.isOpen == true) GoatPrimaryButton(
            text = stringResource(R.string.w4c_handoff_done),
            enabled = step.canFinish && handoff.wasOnTab && !handoff.isFinishing,
            fullWidth = true,
            onClick = onDone,
        )
    }
}
