package dev.poc.crosssync

import android.app.Notification
import android.app.RemoteInput
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap

class CrossSyncNotificationListenerService : NotificationListenerService() {

    private data class ReplyHandle(
        val action: Notification.Action,
        val remoteInput: RemoteInput
    )

    companion object {
        @Volatile
        private var instance: CrossSyncNotificationListenerService? = null
        private val replyHandles = ConcurrentHashMap<String, ReplyHandle>()

        fun requestBind(context: Context) {
            runCatching {
                requestRebind(
                    ComponentName(context, CrossSyncNotificationListenerService::class.java)
                )
            }
        }

        fun requestUnbindIfBound() {
            replyHandles.clear()
            runCatching {
                instance?.requestUnbind()
                PocState.log("[通知] 已主动 requestUnbind() 解绑通知监听服务")
            }
        }

        fun replyToNotification(context: Context, key: String, replyText: String): Pair<Boolean, String> {
            val handle = replyHandles[key]
                ?: return false to "未找到可回复的通知动作或已过期"
            return try {
                val fillIn = Intent()
                val bundle = Bundle().apply {
                    putCharSequence(handle.remoteInput.resultKey, replyText)
                }
                RemoteInput.addResultsToIntent(arrayOf(handle.remoteInput), fillIn, bundle)
                handle.action.actionIntent.send(context, 0, fillIn)
                true to "回复已发送"
            } catch (e: Exception) {
                false to "发送回复失败: ${e.message}"
            }
        }

        fun dismissNotification(key: String) {
            val svc = instance
            if (svc != null) {
                if (key == "*") {
                    svc.cancelAllNotifications()
                } else {
                    svc.cancelNotification(key)
                }
            }
            if (key == "*") {
                replyHandles.clear()
            } else {
                replyHandles.remove(key)
            }
            // 同步清除通知后保留记录，仅标为已清除+已读
            PocState.markNotificationDismissed(key)
        }
    }

    override fun onListenerConnected() {
        super.onListenerConnected()
        instance = this
        // 如果当前并未处于 L0 活跃态（例如刚开机或休眠态），立刻主动解绑保持零后台！
        val active = PocState.lifecycleState.startsWith("ACTIVE")
        if (!active) {
            PocState.log("[通知] 非活跃态自动解绑通知服务")
            requestUnbind()
        } else {
            PocState.log("[通知] 通知监听已按需绑定上线")
        }
    }

    override fun onListenerDisconnected() {
        super.onListenerDisconnected()
        instance = null
        replyHandles.clear()
    }

    override fun onNotificationPosted(sbn: StatusBarNotification?) {
        sbn ?: return
        val extras = sbn.notification.extras
        val allowSelfTest = extras.getBoolean("crosssync_allow_forward", false)
        if (sbn.packageName == packageName && !allowSelfTest) return
        if (PocState.notificationsMode == "OFF") return
        val isActive = PocState.lifecycleState.startsWith("ACTIVE")
        if (!isActive) return

        val title = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString() ?: ""
        val text = extras.getCharSequence(Notification.EXTRA_TEXT)?.toString() ?: ""
        if (title.isBlank() && text.isBlank()) return

        // 检查是否支持 RemoteInput 快捷回复
        var canReply = false
        val actions = sbn.notification.actions
        if (actions != null) {
            for (act in actions) {
                val ri = act.remoteInputs?.firstOrNull()
                if (ri != null && act.actionIntent != null) {
                    replyHandles[sbn.key] = ReplyHandle(act, ri)
                    canReply = true
                    break
                }
            }
        }

        val appName = runCatching {
            val ai = packageManager.getApplicationInfo(sbn.packageName, 0)
            packageManager.getApplicationLabel(ai).toString()
        }.getOrDefault(sbn.packageName)

        PocState.upsertNotification(
            notifKey = sbn.key,
            appName = appName,
            title = title,
            text = text,
            canDismiss = sbn.isClearable
        )

        val json = JSONObject().apply {
            put("type", "NotificationPost")
            put("notif_key", sbn.key)
            put("package_name", sbn.packageName)
            put("app_name", appName)
            put("title", title)
            put("text", text)
            put("can_reply", canReply)
            put("can_dismiss", sbn.isClearable)
        }
        SyncSessionService.sendOutbound(json)
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification?) {
        sbn ?: return
        replyHandles.remove(sbn.key)
        PocState.markNotificationDismissed(sbn.key)
        if (PocState.notificationsMode == "OFF") return
        val json = JSONObject().apply {
            put("type", "NotificationRemove")
            put("notif_key", sbn.key)
        }
        SyncSessionService.sendOutbound(json)
    }
}
