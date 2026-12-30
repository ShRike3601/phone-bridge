package dev.phonebridge

import android.util.Base64
import java.io.IOException
import java.net.URL
import java.net.URLEncoder
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.HostnameVerifier
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.X509TrustManager

/**
 * HTTPS to the laptop. Trust = the cert's SHA-256 fingerprint from the pairing QR, nothing else.
 * Connections to the laptop's Wi-Fi Direct address go through that network only ([WifiDirect.network]),
 * never the phone's default one; if the group isn't joined they fail at once.
 */
class Api(fingerprint: String, private val token: String?, private val port: Int) {
    private val ssl: javax.net.ssl.SSLSocketFactory = factoryFor(fingerprint)

    companion object {
        private val sslCache = java.util.concurrent.ConcurrentHashMap<String, javax.net.ssl.SSLSocketFactory>()
        private fun factoryFor(fp: String): javax.net.ssl.SSLSocketFactory = sslCache.getOrPut(fp) {
            val base = SSLContext.getInstance("TLSv1.3").apply { init(null, arrayOf(Pin(fp)), null) }.socketFactory
            object : javax.net.ssl.SSLSocketFactory() {
                private fun tls13(s: java.net.Socket): java.net.Socket {
                    if (s is javax.net.ssl.SSLSocket) {
                        val supported = s.supportedProtocols
                        if ("TLSv1.3" in supported) s.enabledProtocols = arrayOf("TLSv1.3")
                    }
                    return s
                }
                override fun getDefaultCipherSuites() = base.defaultCipherSuites
                override fun getSupportedCipherSuites() = base.supportedCipherSuites
                override fun createSocket(s: java.net.Socket?, host: String?, port: Int, autoClose: Boolean) = tls13(base.createSocket(s, host, port, autoClose))
                override fun createSocket(host: String?, port: Int) = tls13(base.createSocket(host, port))
                override fun createSocket(host: String?, port: Int, localHost: java.net.InetAddress?, localPort: Int) = tls13(base.createSocket(host, port, localHost, localPort))
                override fun createSocket(host: java.net.InetAddress?, port: Int) = tls13(base.createSocket(host, port))
                override fun createSocket(addr: java.net.InetAddress?, port: Int, localAddr: java.net.InetAddress?, localPort: Int) = tls13(base.createSocket(addr, port, localAddr, localPort))
            }
        }
    }

    fun conn(host: String, path: String, method: String = "GET", body: String? = null, timeout: Int = 5000, from: Long = 0, read: Int = 30_000): HttpsURLConnection {
        val c = open(host, path)
        c.connectTimeout = timeout
        c.readTimeout = read // 0 = an open-ended stream
        c.requestMethod = method
        token?.let { c.setRequestProperty("Authorization", "Bearer $it") }
        if (from > 0) c.setRequestProperty("Range", "bytes=$from-")
        if (body != null) {
            c.doOutput = true
            c.setRequestProperty("Content-Type", "application/json")
            c.outputStream.use { it.write(body.toByteArray()) }
        }
        val code = c.responseCode
        cipher = c.cipherSuite
        if (code != 200 && !(from > 0 && code == 206)) {
            c.disconnect()
            throw IOException(if (code == 401) "Not authorized: pair again" else "PC answered HTTP $code")
        }
        return c
    }

    /** Open-ended streaming POST (screen share). The caller writes the body and reads the response at the end. */
    fun upload(host: String, path: String): HttpsURLConnection {
        val c = open(host, path)
        c.connectTimeout = 5000
        c.requestMethod = "POST"
        c.doOutput = true
        c.setChunkedStreamingMode(64 * 1024)
        token?.let { c.setRequestProperty("Authorization", "Bearer $it") }
        return c
    }

    private fun open(host: String, path: String): HttpsURLConnection {
        val url = URL("https://${if (':' in host) "[$host]" else host}:$port$path")
        val net = if (host == WifiDirect.host) WifiDirect.network ?: throw IOException("Wi-Fi Direct not joined") else null
        val c = (net?.openConnection(url) ?: url.openConnection()) as HttpsURLConnection
        c.sslSocketFactory = ssl
        c.hostnameVerifier = HostnameVerifier { _, _ -> true } // identity is checked by the pin, not the IP
        return c
    }

    fun get(host: String, path: String) = conn(host, path).inputStream.bufferedReader().use { it.readText() }
    fun post(host: String, path: String, body: String) = conn(host, path, "POST", body).inputStream.bufferedReader().use { it.readText() }
    fun ping(host: String, timeout: Int = if (Links.isInternet(host)) 5000 else 1500) = try {
        val c = open(host, "/ping")
        c.connectTimeout = timeout; c.readTimeout = timeout; c.requestMethod = "GET"
        token?.let { c.setRequestProperty("Authorization", "Bearer $it") }
        val ok = c.responseCode in 200..299
        c.disconnect()
        ok
    } catch (e: Exception) { false }

    private class Pin(private val fp: String) : X509TrustManager {
        override fun checkServerTrusted(chain: Array<X509Certificate>, authType: String) {
            val got = Base64.encodeToString(
                MessageDigest.getInstance("SHA-256").digest(chain[0].encoded),
                Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP,
            )
            if (got != fp) throw CertificateException("PC certificate does not match the paired one")
        }
        override fun checkClientTrusted(chain: Array<X509Certificate>, authType: String) = throw CertificateException()
        override fun getAcceptedIssuers(): Array<X509Certificate> = arrayOf()
    }
}

/** Cipher suite of the last connection, shown in the status line. */
@Volatile var cipher: String = ""

fun enc(s: String): String = URLEncoder.encode(s, "UTF-8")
