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
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.flow.Flow
import si.goat.mobile.R
import si.goat.mobile.core.models.HostScopedThreadId
import si.goat.mobile.designsystem.components.GoatPrimaryButton
import si.goat.mobile.designsystem.theme.GoatTheme
import si.goat.mobile.navigation.GoatThreadRef

/** Where a step stands that only a person can do. */
data class RemoteBrowserStep(val isOpen: Boolean, val isBusy: Boolean, val canFinish: Boolean, val error: String?)

/** A step to do in a page of [thread]. [finish] tells the agent to go on. */
class RemoteBrowserHandoff(val thread: GoatThreadRef, val step: Flow<RemoteBrowserStep>, val finish: () -> Unit)

/** Hands a step from its card to the browser view that the card opens. A route carries plain data only. Main thread. */
object RemoteBrowserHandoffs {
    private var next: RemoteBrowserHandoff? = null

    fun offer(handoff: RemoteBrowserHandoff) {
        next = handoff
    }

    /** The step for the view of [threadKey], once. A view opened in another way has none. */
    fun take(threadKey: String): RemoteBrowserHandoff? {
        val offered = next
        next = null
        return offered?.takeIf { threadKey == it.thread.threadId || threadKey == HostScopedThreadId.format(it.thread.environmentId, it.thread.threadId) }
    }
}

/** Keeps the step as long as the page is on the navigation stack. */
internal class RemoteBrowserHandoffHolder(val handoff: RemoteBrowserHandoff?) : ViewModel()

/** Under the browser view while a step is open: tells the agent to go on, then leaves. */
@Composable
internal fun RemoteBrowserHandoffBar(handoff: RemoteBrowserHandoff, onReleaseControl: () -> Unit, onLeave: () -> Unit) {
    val step = handoff.step.collectAsStateWithLifecycle(initialValue = null).value ?: return
    var isFinished by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(step.isOpen, isFinished) { if (isFinished && !step.isOpen) onLeave() }
    if (!step.isOpen) return
    val colors = GoatTheme.colors
    Column(
        modifier = Modifier.fillMaxWidth().background(colors.card).padding(horizontal = 12.dp).padding(bottom = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        step.error?.takeIf { it.isNotBlank() }?.let {
            Text(it, style = GoatTheme.type.caption, color = colors.danger, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
        }
        GoatPrimaryButton(
            text = stringResource(R.string.w4c_handoff_done),
            enabled = step.canFinish && !step.isBusy,
            fullWidth = true,
            onClick = {
                isFinished = true
                onReleaseControl()
                handoff.finish()
            },
        )
    }
}
