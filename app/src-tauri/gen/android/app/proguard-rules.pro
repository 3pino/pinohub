# The core (libbox) calls into the hub's Kotlin through JNI (PlatformInterface, CommandServerHandler,
# LocalDNSTransport, ...): R8 cannot see those calls, so keep the hub as it is.
# libbox's own classes are kept by the rules inside libbox.aar.
-keep class dev.pinohub.hub.** { *; }
