package com.phoneuse.model

// From OpenPhoneUse model/StreamedLaunch.kt:18-19 (MIT): which intent actions count as a system settings page.
object SettingsPanel {
    private val settingsPage = Regex("""android\.settings\.(?:[A-Z_]+_)?SETTINGS""")
    fun isPanel(value: String) = value.length <= 120 && settingsPage.matches(value)
}
