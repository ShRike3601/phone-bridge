plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "dev.phonebridge"
    compileSdk = 35
    defaultConfig {
        applicationId = "dev.phonebridge"
        minSdk = 29
        targetSdk = 35
        versionCode = 15
        versionName = "1.5.5"
    }
    // Release key: outside the project, in ~/.gradle/gradle.properties (pbKeystore, pbKeyPassword).
    // Keep a backup of it: without it, friends' phones can't take updates (Android checks the key).
    signingConfigs {
        create("release") {
            val ks = providers.gradleProperty("pbKeystore").orNull
            if (ks != null) {
                storeFile = file(ks)
                storeType = "PKCS12"
                storePassword = providers.gradleProperty("pbKeyPassword").get()
                keyAlias = "phonebridge"
                keyPassword = storePassword
            }
        }
    }
    buildTypes {
        release { signingConfig = signingConfigs.getByName("release") } // not debuggable: other tools can't read the app's keys
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
}

dependencies {
    implementation("com.journeyapps:zxing-android-embedded:4.3.0") // offline QR scanner, no Google services
    implementation("androidx.core:core:1.13.1") // FileProvider, to hand downloaded files to viewer apps
    testImplementation("junit:junit:4.13.2") // `gradle testDebugUnitTest`: pure logic only (link ranking, pairing checks)
}
