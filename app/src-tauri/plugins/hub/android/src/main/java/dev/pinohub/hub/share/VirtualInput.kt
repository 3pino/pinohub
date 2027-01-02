package dev.pinohub.hub.share

import android.system.Os
import android.system.OsConstants
import java.io.FileDescriptor
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.system.exitProcess

/**
 * The virtual mouse and the two virtual keyboards (JIS and US) through /dev/uhid, in a process of the shell
 * user which [VirtualDevices] starts with app_process. It types what comes on stdin ([ShareInput]) and says
 * `ready`, then `entered` once the cursor is inside the screen. It ends, and takes the devices with it, when stdin
 * closes. Creating a keyboard makes Android make the activity in front again, so the devices stay until then.
 */
object VirtualInput {
    private const val UHID_DESTROY = 1
    private const val UHID_OPEN = 4
    private const val UHID_CREATE2 = 11
    private const val UHID_INPUT2 = 12
    private const val BUS_USB = 3
    private const val VENDOR = 0x1209
    private const val EVENT_SIZE = 4 + 128 + 64 + 64 + 2 + 2 + 4 * 4 + 4096

    /** A bound only: Android opens a new input device in a fraction of this. */
    private const val OPEN_WAIT_S = 1L

    /** HID country codes: Android picks the layout from them. */
    private const val COUNTRY_JAPAN = 15
    private const val COUNTRY_US = 33

    @JvmStatic
    fun main(args: Array<String>) {
        try {
            run()
        } catch (t: Throwable) {
            println("error ${t.javaClass.simpleName}: ${t.message}")
            exitProcess(1)
        }
        exitProcess(0)
    }

    private fun run() {
        val opened = CountDownLatch(1)
        val devices = mapOf(
            ShareInput.Device.MOUSE to create("Pinohub Mouse", 1, 0, MOUSE, opened),
            ShareInput.Device.KEYS_JIS to create("Pinohub Keyboard JIS", 2, COUNTRY_JAPAN, KEYBOARD),
            ShareInput.Device.KEYS_US to create("Pinohub Keyboard US", 3, COUNTRY_US, KEYBOARD),
        )
        val input = ShareInput()
        // What is sent to a mouse which Android has not opened yet is lost, and with it the place of the cursor
        opened.await(OPEN_WAIT_S, TimeUnit.SECONDS)
        println("ready")
        while (true) {
            val line = readlnOrNull() ?: break
            for (report in input.line(line)) send(devices.getValue(report.device), report.bytes)
            if (line.startsWith("enter ")) println("entered")
        }
        for (report in input.release()) send(devices.getValue(report.device), report.bytes)
        for (fd in devices.values) destroy(fd)
    }

    private fun create(
        name: String,
        product: Int,
        country: Int,
        descriptor: IntArray,
        opened: CountDownLatch? = null,
    ): FileDescriptor {
        val fd = Os.open("/dev/uhid", OsConstants.O_RDWR, 0)
        val event = ByteBuffer.allocate(EVENT_SIZE).order(ByteOrder.LITTLE_ENDIAN)
        event.putInt(UHID_CREATE2)
        event.put(name, 128)
        event.put("", 64)
        event.put(name, 64)
        event.putShort(descriptor.size.toShort())
        event.putShort(BUS_USB.toShort())
        event.putInt(VENDOR)
        event.putInt(product)
        event.putInt(0)
        event.putInt(country)
        descriptor.forEach { event.put(it.toByte()) }
        Os.write(fd, event.array(), 0, event.position())
        // The kernel queues what it has to say (start, open, LEDs): it is read so that the queue does not fill
        Thread {
            val queued = ByteArray(EVENT_SIZE + 16)
            val type = ByteBuffer.wrap(queued).order(ByteOrder.LITTLE_ENDIAN)
            runCatching {
                while (Os.read(fd, queued, 0, queued.size) > 0) {
                    if (type.getInt(0) == UHID_OPEN) opened?.countDown()
                }
            }
        }.apply { isDaemon = true }.start()
        return fd
    }

    private fun ByteBuffer.put(text: String, size: Int) {
        val bytes = text.toByteArray()
        val start = position()
        put(bytes, 0, minOf(bytes.size, size - 1))
        position(start + size)
    }

    private fun send(fd: FileDescriptor, report: List<Byte>) {
        val event = ByteBuffer.allocate(4 + 2 + report.size).order(ByteOrder.LITTLE_ENDIAN)
        event.putInt(UHID_INPUT2).putShort(report.size.toShort()).put(report.toByteArray())
        Os.write(fd, event.array(), 0, event.position())
    }

    private fun destroy(fd: FileDescriptor) {
        val event = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(UHID_DESTROY)
        Os.write(fd, event.array(), 0, 4)
        Os.close(fd)
    }

    private val MOUSE = intArrayOf(
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00,
        // 5 buttons
        0x05, 0x09, 0x19, 0x01, 0x29, 0x05, 0x15, 0x00, 0x25, 0x01, 0x95, 0x05, 0x75, 0x01, 0x81, 0x02,
        0x95, 0x01, 0x75, 0x03, 0x81, 0x01,
        // X and Y, 16 bits, relative
        0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x16, 0x01, 0x80, 0x26, 0xFF, 0x7F, 0x75, 0x10, 0x95, 0x02, 0x81, 0x06,
        // Wheel
        0x09, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06,
        // Horizontal wheel
        0x05, 0x0C, 0x0A, 0x38, 0x02, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06,
        0xC0, 0xC0,
    )

    private val KEYBOARD = intArrayOf(
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01,
        // Modifiers
        0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02,
        0x95, 0x01, 0x75, 0x08, 0x81, 0x01,
        // LEDs
        0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01,
        // Keys up to usage 0xFF: the Japanese ones are above the usual 0x65
        0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x05, 0x07, 0x19, 0x00, 0x2A, 0xFF, 0x00, 0x81, 0x00,
        0xC0,
    )
}
