// SPDX-License-Identifier: MIT
// Origin: OpenPhoneUse (https://github.com/joungminsung/OpenPhoneUse), commit 1230431,
// app/src/main/java/com/phoneuse/agent/ScreenWatch.kt. Copyright (c) 2026 joungminsung.
// Changed by Parachute: only this data class.
package com.phoneuse.agent

// From OpenPhoneUse agent/ScreenWatch.kt:10 (MIT). Only this type is needed by the device layer.
data class QuickSettle(val how: String, val remainingMs: Long)
