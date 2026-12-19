package dev.poc.crosssync

import android.app.NotificationManager
import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.core.app.NotificationCompat

class TestNotificationReplyReceiver : BroadcastReceiver() {
    companion object {
        const val ACTION_TEST_REPLY = "dev.poc.crosssync.ACTION_TEST_NOTIF_REPLY"
        const val KEY_TEST_REPLY = "key_test_reply_text"
        const val EXTRA_NOTIF_ID = "extra_test_notif_id"
        const val CHANNEL_TEST_NOTIF = "crosssync_test_notif"
    }

    override fun onReceive(context: Context, intent: Intent) {
        val results = RemoteInput.getResultsFromIntent(intent) ?: return
        val replyText = results.getCharSequence(KEY_TEST_REPLY)?.toString()?.trim().orEmpty()
        if (replyText.isEmpty()) return

        val notifId = intent.getIntExtra(EXTRA_NOTIF_ID, 2001)
        PocState.log("[测试通知] 收到来自电脑的远程回复: $replyText")
        PocState.addChat(false, "测试通知回复验证", "电脑远程回复成功: $replyText")

        // 更新手机侧原通知（不重复触发转发）以直观反馈回复已送达手机
        val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val updated = NotificationCompat.Builder(context, CHANNEL_TEST_NOTIF)
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle("CrossSync 测试通知（已回复）")
            .setContentText("已收到桌面回复：$replyText")
            .setAutoCancel(true)
            .build()
        nm.notify(notifId, updated)
    }
}
