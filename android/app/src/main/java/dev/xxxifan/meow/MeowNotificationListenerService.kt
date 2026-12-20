package dev.xxxifan.meow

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

class MeowNotificationListenerService : NotificationListenerService() {

    private data class ReplyHandle(
        val action: Notification.Action,
        val remoteInput: RemoteInput
    )

    companion object {
        @Volatile
        private var instance: MeowNotificationListenerService? = null
        private val replyHandles = ConcurrentHashMap<String, ReplyHandle>()
        private val syncedNotifKeys = ConcurrentHashMap.newKeySet<String>()

        fun isBound(): Boolean = instance != null

        fun requestBind(context: Context) {
            if (instance != null) return
            runCatching {
                requestRebind(
                    ComponentName(context, MeowNotificationListenerService::class.java)
                )
            }
        }

        fun requestUnbindIfBound() {
            replyHandles.clear()
            syncedNotifKeys.clear()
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
                syncedNotifKeys.clear()
            } else {
                replyHandles.remove(key)
                syncedNotifKeys.remove(key)
            }
            // 同步清理通知后保留记录，仅标为已清理+已读
            PocState.markNotificationDismissed(key)
        }
    }

    override fun onListenerConnected() {
        super.onListenerConnected()
        PocState.initLogging(applicationContext)
        instance = this
        // 仅在彻底关闭(DEEP_OFF)或用户关闭通知同步时解绑；L1 低功耗待机时保持系统轻钩子就绪，避免三星/Android 15 频繁 unbind/rebind 导致系统节流收不到通知
        if (PocState.lifecycleState == "DEEP_OFF" || PocState.notificationsMode == "OFF") {
            PocState.log("[通知] 彻底关闭/已暂停通知，自动解绑通知服务")
            requestUnbind()
        } else {
            PocState.log("[通知] 通知监听已绑定就绪")
        }
        PocState.notifyUi()
    }

    override fun onListenerDisconnected() {
        super.onListenerDisconnected()
        instance = null
        replyHandles.clear()
        syncedNotifKeys.clear()
        PocState.notifyUi()
    }

    private fun isSystemOrVendorApp(pkg: String): Boolean {
        if (pkg == "android" ||
            pkg.startsWith("com.android.") ||
            pkg.startsWith("com.sec.") ||
            pkg.startsWith("com.samsung.") ||
            pkg.startsWith("com.google.android.") ||
            pkg.startsWith("com.miui.") ||
            pkg.startsWith("com.xiaomi.") ||
            pkg.startsWith("com.huawei.") ||
            pkg.startsWith("com.oplus.") ||
            pkg.startsWith("com.coloros.") ||
            pkg.startsWith("com.vivo.") ||
            pkg.startsWith("com.oneplus.")
        ) {
            return true
        }
        return runCatching {
            val ai = packageManager.getApplicationInfo(pkg, 0)
            val flags = ai.flags
            (flags and android.content.pm.ApplicationInfo.FLAG_SYSTEM) != 0 ||
                (flags and android.content.pm.ApplicationInfo.FLAG_UPDATED_SYSTEM_APP) != 0
        }.getOrDefault(false)
    }

    override fun onNotificationPosted(sbn: StatusBarNotification?) {
        sbn ?: return
        val extras = sbn.notification.extras
        val allowSelfTest = extras.getBoolean("meow_allow_forward", false)
        if (sbn.packageName == packageName && !allowSelfTest) return
        if (PocState.notificationsMode == "OFF") return
        val isActive = PocState.lifecycleState.startsWith("ACTIVE")
        if (!isActive) return

        // 开启「不同步系统通知」后，过滤系统应用与厂商预装官方 App（自发测试通知不受影响）
        if (PocState.ignoreSystemNotifications && !allowSelfTest && isSystemOrVendorApp(sbn.packageName)) {
            return
        }

        val title = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString() ?: ""
        val text = extras.getCharSequence(Notification.EXTRA_TEXT)?.toString() ?: ""
        if (title.isBlank() && text.isBlank()) return

        // 通知 update 不重复同步：同一个 notif_key 仍在通知栏内且已同步过，不再重复推送
        if (!syncedNotifKeys.add(sbn.key)) {
            return
        }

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
        syncedNotifKeys.remove(sbn.key)
        PocState.markNotificationDismissed(sbn.key)
        if (PocState.notificationsMode == "OFF") return
        val json = JSONObject().apply {
            put("type", "NotificationRemove")
            put("notif_key", sbn.key)
        }
        SyncSessionService.sendOutbound(json)
    }
}
