import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import java.util.Properties

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "dev.pinohub.hub"
    compileSdk = 36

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
    // Installs and updates with the shell's rights (installer/)
    implementation("dev.rikka.shizuku:api:${versions.getProperty("shizuku")}")
    implementation("dev.rikka.shizuku:provider:${versions.getProperty("shizuku")}")
    // The WebSocket to 3Pino Works Server and the clips' downloads (push/)
    implementation("com.squareup.okhttp3:okhttp:${versions.getProperty("okhttp")}")
    implementation(project(":tauri-android"))
    testImplementation("junit:junit:${versions.getProperty("junit")}")
    // Android's org.json is a stub on the JVM: use the real implementation in tests.
    testImplementation("org.json:json:${versions.getProperty("json")}")
}
