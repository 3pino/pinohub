package dev.pinohub.proto;

import android.os.IBinder;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.view.InputDevice;

import java.io.BufferedReader;
import java.io.FileDescriptor;
import java.io.InputStreamReader;
import java.io.InterruptedIOException;
import java.lang.reflect.Method;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;

/**
 * Makes a virtual USB mouse and keyboard through /dev/uhid. Run as the shell user, which is what a Shizuku service
 * would be:
 *
 * <pre>CLASSPATH=$(pm path dev.pinohub.proto | cut -d: -f2) app_process /system/bin dev.pinohub.proto.UhidMain 15</pre>
 *
 * The argument is the HID country code of the keyboard. Commands are read from stdin, one a line.
 */
public final class UhidMain {
    private static final int UHID_DESTROY = 1;
    private static final int UHID_CREATE2 = 11;
    private static final int UHID_INPUT2 = 12;
    private static final int BUS_USB = 3;
    private static final int VENDOR = 0x1209;
    private static final int EVENT_SIZE = 4 + 128 + 64 + 64 + 2 + 2 + 4 * 4 + 4096;
    private static final String KEYBOARD_NAME = "Pinohub Probe Keyboard";

    private static final int[] MOUSE = {
            0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00,
            // 5 buttons
            0x05, 0x09, 0x19, 0x01, 0x29, 0x05, 0x15, 0x00, 0x25, 0x01, 0x95, 0x05, 0x75, 0x01, 0x81, 0x02,
            0x95, 0x01, 0x75, 0x03, 0x81, 0x01,
            // X and Y, 16 bits, relative
            0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x16, 0x01, 0x80, 0x26, 0xFF, 0x7F, 0x75, 0x10, 0x95, 0x02, 0x81, 0x06,
            // wheel
            0x09, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06,
            // horizontal wheel
            0x05, 0x0C, 0x0A, 0x38, 0x02, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06,
            0xC0, 0xC0};

    private static final int[] KEYBOARD = {
            0x05, 0x01, 0x09, 0x06, 0xA1, 0x01,
            // modifiers
            0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02,
            0x95, 0x01, 0x75, 0x08, 0x81, 0x01,
            // LEDs
            0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01,
            // keys: up to usage 0xFF, because the Japanese keys are above the usual 0x65
            0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x05, 0x07, 0x19, 0x00, 0x2A, 0xFF, 0x00, 0x81, 0x00,
            0xC0};

    public static void main(String[] args) throws Exception {
        int country = Integer.parseInt(args[0]);
        FileDescriptor mouse = create("Pinohub Probe Mouse", 1, 0, MOUSE);
        FileDescriptor keyboard = create(KEYBOARD_NAME, country == 15 ? 2 : 3, country, KEYBOARD);
        System.out.println("ready");

        int buttons = 0;
        BufferedReader in = new BufferedReader(new InputStreamReader(System.in));
        String line;
        while ((line = in.readLine()) != null) {
            String[] word = line.trim().split("\\s+");
            if (word[0].equals("q")) {
                break;
            }
            switch (word[0]) {
                case "m":
                    mouse(mouse, buttons, number(word[1]), number(word[2]), 0, 0);
                    break;
                case "b":
                    buttons = number(word[1]);
                    mouse(mouse, buttons, 0, 0, 0, 0);
                    break;
                case "w":
                    mouse(mouse, buttons, 0, 0, number(word[1]), number(word[2]));
                    break;
                case "k": {
                    byte[] report = new byte[8];
                    report[0] = (byte) number(word[1]);
                    for (int i = 2; i < word.length && i < 8; i++) {
                        report[i] = (byte) number(word[i]);
                    }
                    send(keyboard, report);
                    break;
                }
                case "s":
                    Thread.sleep(number(word[1]));
                    break;
                case "o":
                    override(word[1]);
                    break;
                case "D":
                    delegate(number(word[1]), number(word[2]) != 0);
                    break;
                default:
                    System.out.println("unknown " + line);
                    continue;
            }
            System.out.println("ok " + line);
        }
        destroy(mouse);
        destroy(keyboard);
        System.exit(0);
    }

    private static int number(String word) {
        return Integer.decode(word);
    }

    private static FileDescriptor create(String name, int product, int country, int[] descriptor) throws Exception {
        FileDescriptor fd = Os.open("/dev/uhid", OsConstants.O_RDWR, 0);
        ByteBuffer event = ByteBuffer.allocate(EVENT_SIZE).order(ByteOrder.LITTLE_ENDIAN);
        event.putInt(UHID_CREATE2);
        put(event, name, 128);
        put(event, "", 64);
        put(event, name, 64);
        event.putShort((short) descriptor.length);
        event.putShort((short) BUS_USB);
        event.putInt(VENDOR);
        event.putInt(product);
        event.putInt(0);
        event.putInt(country);
        for (int b : descriptor) {
            event.put((byte) b);
        }
        Os.write(fd, event.array(), 0, event.position());
        Thread reader = new Thread(() -> drain(fd, name));
        reader.setDaemon(true);
        reader.start();
        return fd;
    }

    private static void put(ByteBuffer buffer, String text, int size) {
        byte[] bytes = text.getBytes(StandardCharsets.UTF_8);
        int start = buffer.position();
        buffer.put(bytes, 0, Math.min(bytes.length, size - 1));
        buffer.position(start + size);
    }

    /** The kernel queues what it has to say (start, open, LEDs); it is read so that the queue does not fill. */
    private static void drain(FileDescriptor fd, String name) {
        byte[] event = new byte[EVENT_SIZE + 16];
        try {
            while (Os.read(fd, event, 0, event.length) > 0) {
                System.out.println("uhid " + name + " event " + (event[0] & 0xFF));
            }
        } catch (ErrnoException | InterruptedIOException e) {
            System.out.println("uhid " + name + " closed");
        }
    }

    private static void mouse(FileDescriptor fd, int buttons, int x, int y, int wheel, int pan) throws Exception {
        ByteBuffer report = ByteBuffer.allocate(7).order(ByteOrder.LITTLE_ENDIAN);
        report.put((byte) buttons).putShort((short) x).putShort((short) y).put((byte) wheel).put((byte) pan);
        send(fd, report.array());
    }

    private static void send(FileDescriptor fd, byte[] report) throws Exception {
        ByteBuffer event = ByteBuffer.allocate(4 + 2 + report.length).order(ByteOrder.LITTLE_ENDIAN);
        event.putInt(UHID_INPUT2).putShort((short) report.length).put(report);
        Os.write(fd, event.array(), 0, event.position());
    }

    private static void destroy(FileDescriptor fd) throws Exception {
        ByteBuffer event = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN);
        event.putInt(UHID_DESTROY);
        Os.write(fd, event.array(), 0, 4);
        Os.close(fd);
    }

    /**
     * Lends the shell's INTERNAL_SYSTEM_WINDOW to the app (what UiAutomation does), so that the app can put windows
     * above the status bar. The permission is looked at when a window is added: it can be taken back right after.
     */
    private static void delegate(int uid, boolean on) {
        try {
            Object activity = Class.forName("android.app.ActivityManager").getMethod("getService").invoke(null);
            Class<?> type = Class.forName("android.app.IActivityManager");
            if (on) {
                type.getMethod("startDelegateShellPermissionIdentity", int.class, String[].class)
                        .invoke(activity, uid, new String[] {"android.permission.INTERNAL_SYSTEM_WINDOW"});
            } else {
                type.getMethod("stopDelegateShellPermissionIdentity").invoke(activity);
            }
            System.out.println("delegate " + on);
        } catch (ReflectiveOperationException e) {
            Throwable cause = e.getCause() != null ? e.getCause() : e;
            System.out.println("delegate failed: " + cause);
        }
    }

    /**
     * Sets the layout of the virtual keyboard only (Android 16, needs SET_KEYBOARD_LAYOUT, which the shell has).
     * These are hidden APIs, so they are reached by reflection.
     */
    private static void override(String descriptor) {
        try {
            Method service = Class.forName("android.os.ServiceManager").getMethod("getService", String.class);
            Object input = Class.forName("android.hardware.input.IInputManager$Stub")
                    .getMethod("asInterface", IBinder.class).invoke(null, service.invoke(null, "input"));
            Class<?> type = Class.forName("android.hardware.input.IInputManager");
            for (int id : (int[]) type.getMethod("getInputDeviceIds").invoke(input)) {
                InputDevice device = (InputDevice) type.getMethod("getInputDevice", int.class).invoke(input, id);
                if (device == null || !KEYBOARD_NAME.equals(device.getName())) {
                    continue;
                }
                Object identifier = InputDevice.class.getMethod("getIdentifier").invoke(device);
                type.getMethod("setKeyboardLayoutOverrideForInputDevice", identifier.getClass(), String.class)
                        .invoke(input, identifier, descriptor);
                System.out.println("override set on " + id);
                return;
            }
            System.out.println("override: keyboard not found");
        } catch (ReflectiveOperationException e) {
            Throwable cause = e.getCause() != null ? e.getCause() : e;
            System.out.println("override failed: " + cause);
        }
    }
}
