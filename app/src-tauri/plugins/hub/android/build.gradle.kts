import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import java.util.Properties

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "dev.pinohub.hub"
    compileSdk = 37

    defaultConfig {
        minSdk = 26
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_1_8
    }
}

// 版は plugins/gradle-versions.properties
val versions = Properties().apply { file("../../gradle-versions.properties").inputStream().use { load(it) } }

dependencies {
    implementation("androidx.core:core-ktx:${versions.getProperty("androidx.core")}")
    implementation("androidx.activity:activity:${versions.getProperty("androidx.activity")}")
    // The core (sing-box-lx's libbox, scripts/fetch-core.sh). Only compiled against here: a library
    // cannot bundle a local .aar, so the app module packages it (gen/android/app/build.gradle.kts).
    compileOnly(files("../../../libs/libbox.aar"))
    // Installs and updates with the shell's rights (installer/) and the Android settings' fixes:
    // Shizuku through tauri-kit's tauri-plugin-shizuku
    implementation(project(":tauri-plugin-shizuku"))
    // The apps' work before they are updated, and opening them again (installer/): tauri-kit's
    // tauri-plugin-update-restart
    implementation(project(":tauri-plugin-update-restart"))
    // The copy of the settings in the shared storage (data/SharedCopy.kt): tauri-kit's tauri-plugin-shared-settings
    implementation(project(":tauri-plugin-shared-settings"))
    // The diagnostic log (diag/, AppLog): tauri-kit's tauri-plugin-diag
    implementation(project(":tauri-plugin-diag"))
    implementation("dev.rikka.shizuku:api:${versions.getProperty("shizuku")}")
    // The WebSocket to 3pino Works Server and the clips' downloads (push/)
    implementation("com.squareup.okhttp3:okhttp:${versions.getProperty("okhttp")}")
    implementation(project(":tauri-android"))
    testImplementation("junit:junit:${versions.getProperty("junit")}")
    // Android's org.json is a stub on the JVM: use the real implementation in tests.
    testImplementation("org.json:json:${versions.getProperty("json")}")
}
