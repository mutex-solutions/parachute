// SPDX-License-Identifier: MIT
// Origin: phoneaos-agent (https://github.com/Past-da-king/agent, commit 6a29524),
// app/src/main/java/com/past9/phoneaos/assist/AssistService.kt and AssistRecognitionService.kt.
// Copyright (c) 2026 Past-da-king. Adapted for Parachute: the session opens the persistent assistant (a service
// and an overlay pill) instead of a sheet activity, and gathers no screen context or screenshot. See NOTICE.
package dev.parachute.android.assist

import android.app.role.RoleManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.service.voice.VoiceInteractionService
import android.service.voice.VoiceInteractionSession
import android.service.voice.VoiceInteractionSessionService
import android.speech.RecognitionListener
import android.speech.RecognitionService
import android.speech.SpeechRecognizer
import android.util.Log

/**
 * What makes Parachute selectable as the phone's digital assistant (Settings > Apps > Default apps > Digital
 * assistant app). The phone binds this service while the app holds that role and asks it for a session when the
 * user calls the assistant: long-press power, the corner swipe, the assist key.
 */
class AssistService : VoiceInteractionService() {
    override fun onReady() {
        super.onReady()
        // Parachute reads the screen through its accessibility service, when a task needs it. The assistant
        // channel's own screen text and screenshot are never gathered.
        runCatching { setDisabledShowContext(VoiceInteractionSession.SHOW_WITH_ASSIST or VoiceInteractionSession.SHOW_WITH_SCREENSHOT) }
        Log.i(TAG, "assistant service ready")
    }

    companion object {
        const val TAG = "ParachuteAssist"

        /** True when Parachute is the phone's digital assistant. */
        fun held(context: Context): Boolean =
            runCatching { context.getSystemService(RoleManager::class.java).isRoleHeld(RoleManager.ROLE_ASSISTANT) }.getOrDefault(false)

        /**
         * The screen where the user picks the digital assistant. The role cannot be requested with a dialog
         * (Android only allows that for a few roles), so the user chooses Parachute there.
         */
        fun settingsIntent(): Intent = Intent(Settings.ACTION_VOICE_INPUT_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
}

class AssistSessionService : VoiceInteractionSessionService() {
    override fun onNewSession(args: Bundle?): VoiceInteractionSession = AssistSession(this)
}

/**
 * One call of the assistant. It draws nothing: it opens the persistent assistant ([AssistantService], whose pill
 * the overlay draws over the app on screen) and goes away. No activity comes to the front, so the app the user
 * was in stays where it is.
 */
class AssistSession(context: Context) : VoiceInteractionSession(context) {
    private val main = Handler(Looper.getMainLooper())

    override fun onPrepareShow(args: Bundle?, showFlags: Int) {
        super.onPrepareShow(args, showFlags)
        setUiEnabled(false)
    }

    override fun onShow(args: Bundle?, showFlags: Int) {
        super.onShow(args, showFlags)
        Log.i(AssistService.TAG, "session shown flags=$showFlags")
        val ready = Entry.ready(context)
        // While this session is shown the app counts as in the foreground: the service may start with the microphone.
        val started = ready && AssistantService.open(context, "assistant")
        if (!started) {
            // Not set up yet, or the phone refused the service: the invisible entry activity sorts it out.
            runCatching { startAssistantActivity(Entry.intent(context, "assistant")) }
                .onFailure { runCatching { context.startActivity(Entry.intent(context, "assistant")) } }
        }
        // The session has nothing more to do once the assistant is open.
        main.removeCallbacksAndMessages(null)
        main.postDelayed({ runCatching { hide() } }, if (started) 600 else 4_000)
    }

    override fun onHide() {
        main.removeCallbacksAndMessages(null)
        super.onHide()
    }
}

/**
 * Android asks every digital assistant to name a speech recogniser, and makes it the phone's default when the
 * assistant is picked. Parachute has no recogniser service of its own, so this one passes each request on to the
 * best one the phone already has and hands its answers back unchanged. Other apps that ask the phone's default
 * recogniser to listen keep working exactly as before.
 */
class AssistRecognitionService : RecognitionService() {
    private var sr: SpeechRecognizer? = null

    override fun onStartListening(intent: Intent, callback: Callback) {
        release()
        val target = others(this).firstOrNull()
        val r = runCatching { target?.let { SpeechRecognizer.createSpeechRecognizer(this, it) } }.getOrNull()
        if (r == null) {
            runCatching { callback.error(SpeechRecognizer.ERROR_CLIENT) }
            return
        }
        r.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) { runCatching { callback.readyForSpeech(params) } }
            override fun onBeginningOfSpeech() { runCatching { callback.beginningOfSpeech() } }
            override fun onRmsChanged(rmsdB: Float) { runCatching { callback.rmsChanged(rmsdB) } }
            override fun onBufferReceived(buffer: ByteArray?) { runCatching { callback.bufferReceived(buffer) } }
            override fun onEndOfSpeech() { runCatching { callback.endOfSpeech() } }
            override fun onError(error: Int) { runCatching { callback.error(error) }; release() }
            override fun onResults(results: Bundle?) { runCatching { callback.results(results ?: Bundle()) }; release() }
            override fun onPartialResults(partialResults: Bundle?) { runCatching { callback.partialResults(partialResults ?: Bundle()) } }
            override fun onEvent(eventType: Int, params: Bundle?) {}
        })
        sr = r
        runCatching { r.startListening(intent) }.onFailure { runCatching { callback.error(SpeechRecognizer.ERROR_CLIENT) }; release() }
    }

    override fun onStopListening(callback: Callback) { runCatching { sr?.stopListening() } }

    override fun onCancel(callback: Callback) { release() }

    override fun onDestroy() { release(); super.onDestroy() }

    private fun release() {
        runCatching { sr?.cancel() }
        runCatching { sr?.destroy() }
        sr = null
    }

    companion object {
        /** The phone's other recognisers, Google's first: never this app's own. */
        fun others(context: Context): List<ComponentName> = runCatching {
            context.packageManager.queryIntentServices(Intent(SERVICE_INTERFACE), 0)
                .map { ComponentName(it.serviceInfo.packageName, it.serviceInfo.name) }
                .filter { it.packageName != context.packageName }
                .sortedByDescending { it.packageName.startsWith("com.google.") }
        }.getOrDefault(emptyList())
    }
}
