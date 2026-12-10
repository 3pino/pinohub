import java.util.Properties
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("rust")
}

val tauriProperties = Properties().apply {
    val propFile = file("tauri.properties")
    if (propFile.exists()) {
        propFile.inputStream().use { load(it) }
    }
}

// Release signing key. CI: environment variables; locally: ~/.config/pinohub-keys/.
// Updates only install over an app signed with the same key (losing it means reinstalling).
val keyDir = File(System.getProperty("user.home"), ".config/pinohub-keys")
val keystoreFile = System.getenv("PINOHUB_KEYSTORE")?.let { file(it) }
    ?: File(keyDir, "android.jks").takeIf { it.exists() }
val keystorePassword = System.getenv("PINOHUB_KEYSTORE_PASSWORD")
    ?: File(keyDir, "android.password").takeIf { it.exists() }?.readText()?.trim()
val keyAliasName = System.getenv("PINOHUB_KEY_ALIAS") ?: "pinohub"

// The core (sing-box-lx's libbox, scripts/fetch-core.sh). The hub plugin compiles against it;
// the app packages it.
val libboxAar = file("../../../libs/libbox.aar")
if (!libboxAar.exists()) {
    throw GradleException("Missing ${libboxAar.path}: run scripts/fetch-core.sh first")
}

android {
    compileSdk = 37
    namespace = "dev.pinohub.app"
    signingConfigs {
        if (keystoreFile != null && keystorePassword != null) {
            create("release") {
                storeFile = keystoreFile
                storePassword = keystorePassword
                keyAlias = keyAliasName
                keyPassword = keystorePassword
            }
        }
    }
    defaultConfig {
        // Servers on the tailnet are reached over http:// (the path is WireGuard-encrypted).
        manifestPlaceholders["usesCleartextTraffic"] = "true"
        applicationId = "dev.pinohub.app"
        minSdk = 26
        targetSdk = 37
        versionCode = tauriProperties.getProperty("tauri.android.versionCode", "1").toInt()
        versionName = tauriProperties.getProperty("tauri.android.versionName", "1.0")
    }
    buildTypes {
        getByName("debug") {
            // Same key as release, so debug and release builds replace each other without uninstalling.
            signingConfigs.findByName("release")?.let { signingConfig = it }
            isDebuggable = true
            isJniDebuggable = true
            isMinifyEnabled = false
            packaging {
                jniLibs.keepDebugSymbols.add("*/arm64-v8a/*.so")
                jniLibs.keepDebugSymbols.add("*/armeabi-v7a/*.so")
                jniLibs.keepDebugSymbols.add("*/x86/*.so")
                jniLibs.keepDebugSymbols.add("*/x86_64/*.so")
            }
        }
        getByName("release") {
            signingConfigs.findByName("release")?.let { signingConfig = it }
            optimization {
               enable = true
            }
            proguardFiles(
                *fileTree(".") {
                  include("**/*.pro")
                  exclude("build/**")
                }.files.toTypedArray()
            )
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
    buildFeatures {
        buildConfig = true
    }
    // libbox's Go library is loaded from the extracted lib dir (as in LxBox and neptuel).
    packaging {
        jniLibs.useLegacyPackaging = true
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_1_8
    }
}

rust {
    rootDirRel = "../../../"
}

dependencies {
    implementation("androidx.webkit:webkit:1.14.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.lifecycle:lifecycle-process:2.10.0")
    implementation(files(libboxAar))
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.1.4")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.5.0")
}

apply(from = file("tauri.build.gradle.kts"))
