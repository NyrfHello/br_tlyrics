package dev.brtlyrics.app

import android.content.ComponentName
import android.content.Context
import android.provider.Settings
import android.service.notification.NotificationListenerService

/**
 * Authorization token service required by MediaSessionManager.getActiveSessions().
 * No notifications are read or stored.
 */
class LyricsNotificationListener : NotificationListenerService() {
    companion object {
        fun componentName(context: Context): ComponentName =
            ComponentName(context, LyricsNotificationListener::class.java)

        fun hasAccess(context: Context): Boolean {
            val enabled = Settings.Secure.getString(
                context.contentResolver,
                "enabled_notification_listeners",
            ) ?: return false
            val flat = componentName(context).flattenToString()
            return enabled.split(':').any { it.equals(flat, ignoreCase = true) }
        }
    }
}
