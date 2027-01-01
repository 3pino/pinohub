plugins {
    id("com.android.application")
}

android {
    namespace = "dev.pinohub.proto"
    compileSdk = 37

    defaultConfig {
        applicationId = "dev.pinohub.proto"
        minSdk = 34
        targetSdk = 37
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
