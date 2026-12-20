package dev.xxxifan.meow

import java.math.BigInteger
import java.nio.ByteBuffer
import java.security.KeyFactory
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.UUID
import java.util.concurrent.CopyOnWriteArrayList
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

data class ParsedWakeV2(
    val tagHex: String,
    val lanIp: String?,
    val lanPort: Int
)

object WakeCrypto {
    val MASTER_KEY: ByteArray = "meow-sync-default-key-2026-v1".toByteArray(Charsets.UTF_8)
    const val BLE_COMPANY_ID: Int = 0xFFFF
    val BLE_WAKE_MAGIC_V2: ByteArray = byteArrayOf(0x4D, 0x57, 0x02) // "MW" + v2
    const val WAKE_WINDOW_SECS: Long = 30L
    const val DEFAULT_LAN_PORT: Int = 45890

    const val FRAME_HANDSHAKE: Byte = 0x01
    const val FRAME_ENC_CONTROL: Byte = 0x02
    const val FRAME_ENC_FILE_CHUNK: Byte = 0x03

    val SERVICE_UUID: UUID = UUID.fromString("7b5e0001-8c3d-4a2b-9f1e-6d4c2b8a1000")
    val CHAR_TX_UUID: UUID = UUID.fromString("7b5e0002-8c3d-4a2b-9f1e-6d4c2b8a1000")
    val CHAR_RX_UUID: UUID = UUID.fromString("7b5e0003-8c3d-4a2b-9f1e-6d4c2b8a1000")
    val CCCD_UUID: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")

    private val secureRandom = SecureRandom()

    fun currentTimeWindow(): Long = (System.currentTimeMillis() / 1000L) / WAKE_WINDOW_SECS

    fun computeRollingTag(window: Long): ByteArray {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(MASTER_KEY, "HmacSHA256"))
        val buf = ByteBuffer.allocate(8).putLong(window).array()
        return mac.doFinal(buf).copyOfRange(0, 8)
    }

    fun currentRollingTagHex(): String = computeRollingTag(currentTimeWindow()).toHex()

    /**
     * 解析 17 字节 v2 唤醒载荷:
     * [0..3]="MW\x02" | [3..11]=RollingWakeTag(8B) | [11..15]=LAN IPv4(4B) | [15..17]=LAN Port(2B BE)
     */
    fun parseWakePayloadV2(mfgBytes: ByteArray): ParsedWakeV2? {
        if (mfgBytes.size < 17) return null
        if (mfgBytes[0] != BLE_WAKE_MAGIC_V2[0] ||
            mfgBytes[1] != BLE_WAKE_MAGIC_V2[1] ||
            mfgBytes[2] != BLE_WAKE_MAGIC_V2[2]
        ) {
            return null
        }
        val tag = mfgBytes.copyOfRange(3, 11)
        val w = currentTimeWindow()
        val ok = longArrayOf((w - 1).coerceAtLeast(0), w, w + 1)
            .any { computeRollingTag(it).contentEquals(tag) }
        if (!ok) return null

        val b0 = mfgBytes[11].toInt() and 0xFF
        val b1 = mfgBytes[12].toInt() and 0xFF
        val b2 = mfgBytes[13].toInt() and 0xFF
        val b3 = mfgBytes[14].toInt() and 0xFF
        val ip = if (b0 == 0 && b1 == 0 && b2 == 0 && b3 == 0) null else "$b0.$b1.$b2.$b3"
        val port = ((mfgBytes[15].toInt() and 0xFF) shl 8) or (mfgBytes[16].toInt() and 0xFF)
        return ParsedWakeV2(tag.toHex(), ip, if (port > 0) port else DEFAULT_LAN_PORT)
    }

    fun randomBytes32(): ByteArray = ByteArray(32).also { secureRandom.nextBytes(it) }

    fun computeHandshakeMac(role: String, pubUncompressed: ByteArray, nonce: ByteArray): String {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(MASTER_KEY, "HmacSHA256"))
        mac.update(role.toByteArray(Charsets.UTF_8))
        mac.update(pubUncompressed)
        mac.update(nonce)
        return mac.doFinal().toHex()
    }

    fun sha256Hex(data: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(data).toHex()

    private fun bigIntToFixed32(bi: BigInteger): ByteArray {
        val raw = bi.toByteArray()
        val out = ByteArray(32)
        if (raw.size == 32) {
            System.arraycopy(raw, 0, out, 0, 32)
        } else if (raw.size > 32) {
            System.arraycopy(raw, raw.size - 32, out, 0, 32)
        } else {
            System.arraycopy(raw, 0, out, 32 - raw.size, raw.size)
        }
        return out
    }

    fun generateEphemeralP256(): Pair<KeyPair, ByteArray> {
        val kpg = KeyPairGenerator.getInstance("EC")
        kpg.initialize(ECGenParameterSpec("secp256r1"), secureRandom)
        val kp = kpg.generateKeyPair()
        val ecPub = kp.public as ECPublicKey
        val x = bigIntToFixed32(ecPub.w.affineX)
        val y = bigIntToFixed32(ecPub.w.affineY)
        val uncompressed = ByteArray(65)
        uncompressed[0] = 0x04
        System.arraycopy(x, 0, uncompressed, 1, 32)
        System.arraycopy(y, 0, uncompressed, 33, 32)
        return kp to uncompressed
    }

    private fun hkdfExtract(salt: ByteArray, ikm: ByteArray): ByteArray {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(salt, "HmacSHA256"))
        return mac.doFinal(ikm)
    }

    private fun hkdfExpand32(prk: ByteArray, info: String): ByteArray {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(prk, "HmacSHA256"))
        mac.update(info.toByteArray(Charsets.UTF_8))
        mac.update(0x01.toByte())
        return mac.doFinal()
    }

    fun deriveClientSession(
        myKeyPair: KeyPair,
        myNonce: ByteArray,
        serverPubUncompressed: ByteArray,
        serverNonce: ByteArray
    ): E2eeSession {
        require(serverPubUncompressed.size == 65 && serverPubUncompressed[0] == 0x04.toByte()) {
            "服务端 P-256 公钥格式无效"
        }
        val x = BigInteger(1, serverPubUncompressed.copyOfRange(1, 33))
        val y = BigInteger(1, serverPubUncompressed.copyOfRange(33, 65))
        val ecParams = (myKeyPair.public as ECPublicKey).params
        val peerSpec = ECPublicKeySpec(ECPoint(x, y), ecParams)
        val peerPub = KeyFactory.getInstance("EC").generatePublic(peerSpec)

        val ka = KeyAgreement.getInstance("ECDH")
        ka.init(myKeyPair.private)
        ka.doPhase(peerPub, true)
        val shared = ka.generateSecret()

        val ikm = ByteArray(shared.size + myNonce.size + serverNonce.size)
        System.arraycopy(shared, 0, ikm, 0, shared.size)
        System.arraycopy(myNonce, 0, ikm, shared.size, myNonce.size)
        System.arraycopy(serverNonce, 0, ikm, shared.size + myNonce.size, serverNonce.size)

        val prk = hkdfExtract(MASTER_KEY, ikm)
        val keyC2s = hkdfExpand32(prk, "meow-c2s-v2")
        val keyS2c = hkdfExpand32(prk, "meow-s2c-v2")

        return E2eeSession(
            txKey = keyC2s,
            rxKey = keyS2c,
            txPrefix = byteArrayOf('C'.code.toByte(), '2'.code.toByte(), 'S'.code.toByte(), 0),
            rxPrefix = byteArrayOf('S'.code.toByte(), '2'.code.toByte(), 'C'.code.toByte(), 0)
        )
    }

    fun ByteArray.toHex(): String = joinToString("") { "%02x".format(it) }
}

/**
 * 与 Rust 端完全一致的双向独立密钥 + 严格自增防重放 AES-256-GCM 会话
 */
class E2eeSession(
    txKey: ByteArray,
    rxKey: ByteArray,
    private val txPrefix: ByteArray,
    private val rxPrefix: ByteArray
) {
    private val txSpec = SecretKeySpec(txKey, "AES")
    private val rxSpec = SecretKeySpec(rxKey, "AES")
    private var txSeq: Long = 1L
    private var rxMaxSeq: Long = 0L
    private var rxStarted: Boolean = false

    @Synchronized
    fun encrypt(plaintext: ByteArray): Pair<Long, ByteArray> {
        val seq = txSeq++
        val seqBytes = ByteBuffer.allocate(8).putLong(seq).array()
        val nonce = ByteArray(12)
        System.arraycopy(txPrefix, 0, nonce, 0, 4)
        System.arraycopy(seqBytes, 0, nonce, 4, 8)

        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, txSpec, GCMParameterSpec(128, nonce))
        cipher.updateAAD(seqBytes)
        val ct = cipher.doFinal(plaintext)
        return seq to ct
    }

    @Synchronized
    fun decrypt(seq: Long, ciphertext: ByteArray): ByteArray {
        if (rxStarted && seq <= rxMaxSeq) {
            throw SecurityException("检测到重放或乱序帧: seq=$seq <= $rxMaxSeq")
        }
        val seqBytes = ByteBuffer.allocate(8).putLong(seq).array()
        val nonce = ByteArray(12)
        System.arraycopy(rxPrefix, 0, nonce, 0, 4)
        System.arraycopy(seqBytes, 0, nonce, 4, 8)

        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, rxSpec, GCMParameterSpec(128, nonce))
        cipher.updateAAD(seqBytes)
        val pt = cipher.doFinal(ciphertext)
        rxStarted = true
        rxMaxSeq = seq
        return pt
    }
}

data class ChatEntry(
    val seqId: Long,
    val fromPhone: Boolean,
    val isFile: Boolean,
    val sender: String,
    val text: String,
    val time: String
)

data class NotificationRecord(
    val seqId: Long,
    val notifKey: String,
    val appName: String,
    val title: String,
    val text: String,
    val canDismiss: Boolean,
    var isRead: Boolean = false,
    var isDismissed: Boolean = false,
    val time: String
)

sealed class TimelineEntry(val seqId: Long) {
    class Chat(val item: ChatEntry) : TimelineEntry(item.seqId)
    class Notif(val item: NotificationRecord) : TimelineEntry(item.seqId)
}

object PocState {
    @Volatile var lifecycleState: String = "DEEP_OFF"
    @Volatile var activeTransport: String = "NONE" // NONE | BLE | LAN | WIFI_DIRECT
    @Volatile var e2eeEstablished: Boolean = false
    @Volatile var notificationsMode: String = "INTERACTIVE"
    @Volatile var clipboardMode: String = "ON_DEMAND"
    @Volatile var ignoreSystemNotifications: Boolean = false
    @Volatile var peerDeviceName: String? = null
    @Volatile var lastPeerAddress: String? = null
    @Volatile var lastLanEndpoint: String? = null

    private val seqCounter = java.util.concurrent.atomic.AtomicLong(1L)
    private val timelineVersion = java.util.concurrent.atomic.AtomicLong(1L)
    private val chats = CopyOnWriteArrayList<ChatEntry>()
    private val notifications = CopyOnWriteArrayList<NotificationRecord>()
    private val logs = CopyOnWriteArrayList<String>()
    private val listeners = CopyOnWriteArrayList<() -> Unit>()
    private val fmt = SimpleDateFormat("HH:mm:ss", Locale.US)
    private val fileFmt = SimpleDateFormat("yyyy-MM-dd HH:mm:ss.SSS", Locale.US)
    private val logFileLock = Any()
    @Volatile private var persistentLogFile: java.io.File? = null

    fun initLogging(context: android.content.Context) {
        if (persistentLogFile != null) return
        synchronized(logFileLock) {
            if (persistentLogFile != null) return
            runCatching {
                val base = context.applicationContext.getExternalFilesDir(null)
                    ?: context.applicationContext.filesDir
                val dir = java.io.File(base, "logs").apply { mkdirs() }
                persistentLogFile = java.io.File(dir, "meow-android.log")
            }
        }
    }

    private fun appendPersistentLog(line: String) {
        val file = persistentLogFile ?: return
        synchronized(logFileLock) {
            runCatching {
                if (file.exists() && file.length() >= 2L * 1024L * 1024L) {
                    val prev = java.io.File(file.parentFile, "meow-android.prev.log")
                    if (prev.exists()) prev.delete()
                    file.renameTo(prev)
                }
                java.io.FileWriter(file, true).use { fw ->
                    fw.append(line).append('\n')
                    fw.flush()
                }
            }
        }
    }

    fun getRecentLogLines(maxLines: Int = 200): List<String> {
        val file = persistentLogFile
        if (file != null && file.exists()) {
            val fromDisk = runCatching {
                synchronized(logFileLock) {
                    file.readLines(Charsets.UTF_8).takeLast(maxLines)
                }
            }.getOrNull()
            if (!fromDisk.isNullOrEmpty()) return fromDisk
        }
        return logs.toList().takeLast(maxLines)
    }

    fun getTimelineVersion(): Long = timelineVersion.get()

    fun addChat(fromPhone: Boolean, sender: String, text: String, isFile: Boolean = false) {
        val seq = seqCounter.getAndIncrement()
        chats.add(ChatEntry(seq, fromPhone, isFile, sender, text, fmt.format(Date())))
        while (chats.size > 200) {
            chats.removeAt(0)
        }
        timelineVersion.incrementAndGet()
        notifyChanged()
    }

    fun upsertNotification(
        notifKey: String,
        appName: String,
        title: String,
        text: String,
        canDismiss: Boolean
    ) {
        val existingIdx = notifications.indexOfFirst { it.notifKey == notifKey }
        if (existingIdx >= 0) {
            val old = notifications[existingIdx]
            val changed = old.title != title || old.text != text
            notifications[existingIdx] = old.copy(
                appName = appName,
                title = title,
                text = text,
                canDismiss = canDismiss,
                isDismissed = false,
                isRead = if (changed) false else old.isRead,
                time = if (changed) fmt.format(Date()) else old.time
            )
        } else {
            val seq = seqCounter.getAndIncrement()
            notifications.add(
                NotificationRecord(
                    seqId = seq,
                    notifKey = notifKey,
                    appName = appName,
                    title = title,
                    text = text,
                    canDismiss = canDismiss,
                    isRead = false,
                    isDismissed = false,
                    time = fmt.format(Date())
                )
            )
            while (notifications.size > 200) {
                notifications.removeAt(0)
            }
        }
        timelineVersion.incrementAndGet()
        notifyChanged()
    }

    fun markNotificationRead(notifKey: String) {
        var changed = false
        for (i in notifications.indices) {
            val item = notifications[i]
            if (notifKey == "*" || item.notifKey == notifKey) {
                if (!item.isRead) {
                    notifications[i] = item.copy(isRead = true)
                    changed = true
                }
            }
        }
        if (changed) {
            timelineVersion.incrementAndGet()
            notifyChanged()
        }
    }

    fun markNotificationDismissed(notifKey: String) {
        var changed = false
        for (i in notifications.indices) {
            val item = notifications[i]
            if (notifKey == "*" || item.notifKey == notifKey) {
                if (!item.isDismissed || !item.isRead) {
                    notifications[i] = item.copy(isDismissed = true, isRead = true)
                    changed = true
                }
            }
        }
        if (changed) {
            timelineVersion.incrementAndGet()
            notifyChanged()
        }
    }

    fun deleteNotification(notifKey: String) {
        val removed = if (notifKey == "*") {
            val had = notifications.isNotEmpty()
            notifications.clear()
            had
        } else {
            notifications.removeAll { it.notifKey == notifKey }
        }
        if (removed) {
            timelineVersion.incrementAndGet()
            notifyChanged()
        }
    }

    fun getChats(): List<ChatEntry> = chats.toList()

    fun getTimeline(includeNotifications: Boolean = true): List<TimelineEntry> {
        val list = ArrayList<TimelineEntry>(chats.size + if (includeNotifications) notifications.size else 0)
        for (c in chats) list.add(TimelineEntry.Chat(c))
        if (includeNotifications) {
            for (n in notifications) list.add(TimelineEntry.Notif(n))
        }
        list.sortBy { it.seqId }
        return list
    }

    fun log(msg: String) {
        val now = Date()
        val line = "[${fmt.format(now)}] $msg"
        val fullLine = "[${fileFmt.format(now)}] $msg"
        logs.add(line)
        while (logs.size > 160) {
            logs.removeAt(0)
        }
        android.util.Log.i("Meow", msg)
        appendPersistentLog(fullLine)
        notifyChanged()
    }

    fun updateState(state: String, transport: String = activeTransport, e2ee: Boolean = e2eeEstablished) {
        lifecycleState = state
        activeTransport = transport
        e2eeEstablished = e2ee
        notifyChanged()
    }

    fun getLogsText(): String = logs.joinToString("\n")

    fun addListener(l: () -> Unit) {
        listeners.add(l)
    }

    fun removeListener(l: () -> Unit) {
        listeners.remove(l)
    }

    fun notifyUi() {
        notifyChanged()
    }

    private fun notifyChanged() {
        listeners.forEach { runCatching { it() } }
    }
}
