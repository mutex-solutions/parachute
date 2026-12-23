// SPDX-License-Identifier: MIT
// Origin: OpenPhoneUse (https://github.com/joungminsung/OpenPhoneUse), commit 1230431,
// app/src/main/java/com/phoneuse/model/StreamedLaunch.kt. Copyright (c) 2026 joungminsung.
// Changed by Parachute: only the settings-panel check.
package com.phoneuse.model

// From OpenPhoneUse model/StreamedLaunch.kt:18-19 (MIT): which intent actions count as a system settings page.
object SettingsPanel {
    private val settingsPage = Regex("""android\.settings\.(?:[A-Z_]+_)?SETTINGS""")
    fun isPanel(value: String) = value.length <= 120 && settingsPage.matches(value)
}
