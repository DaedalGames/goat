package si.goat.mobile.features.secrets

import si.goat.mobile.core.ffi.DirectSecretScanUniFfi

/** A secret span. Its diagnostic representation deliberately omits the secret value. */
class DetectedSecret(
    val start: Int,
    val end: Int,
    val value: String,
    val name: String,
    val ruleId: String,
) {
    override fun toString(): String =
        "DetectedSecret(start=$start, end=$end, [REDACTED])"
}

/** Keys in composer text. The rules are in the shared core (composer_subagent/secret_scan.rs). */
object ComposerSecretScanner {
    private const val MASK = "••••"
    private const val MAX_NAME_LENGTH = 64
    private const val MAX_SHOWN_PREFIX = 12

    fun detect(text: CharSequence): List<DetectedSecret> =
        if (text.isEmpty()) emptyList() else DirectSecretScanUniFfi.scan(text.toString())

    fun redactDetected(text: String): String =
        detect(text).asReversed().fold(text) { rest, secret -> rest.removeRange(secret.start, secret.end) }

    fun isValidSecretName(name: String, value: CharSequence? = null): Boolean =
        name.isNotEmpty() && DirectSecretScanUniFfi.isValidName(name, value?.toString())

    fun uniqueName(name: String, taken: Set<String>): String {
        val base = if (isValidSecretName(name)) name else "SECRET_TOKEN"
        if (base !in taken) return base
        return generateSequence(2) { it + 1 }.map { "_$it" }.map { base.take(MAX_NAME_LENGTH - it.length) + it }.first { it !in taken }
    }

    /** The end of a long value. A key that names its provider also shows how it starts. */
    fun mask(value: CharSequence): String {
        val raw = value.toString()
        val isWholeKey = detect(raw).singleOrNull()?.let { it.start == 0 && it.end == raw.length } == true
        val prefix = if (isWholeKey) raw.take(raw.take(MAX_SHOWN_PREFIX).indexOfAny(charArrayOf('-', '_', '.')) + 1) else ""
        return if (raw.length - prefix.length < 16) MASK else prefix + MASK + raw.takeLast(4)
    }
}
