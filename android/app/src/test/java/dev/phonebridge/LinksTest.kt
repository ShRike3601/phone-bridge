package dev.phonebridge

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LinksTest {
    @Test fun ranking() {
        val order = listOf("100.89.1.2", WifiDirect.host, "192.168.0.5", Links.USB).sortedBy { Links.rank(it) }
        assertEquals(listOf(Links.USB, "192.168.0.5", WifiDirect.host, "100.89.1.2"), order)
        // Phones that can stay on home Wi-Fi while joined: Wi-Fi Direct first.
        Links.directFirst = true
        val near = listOf("100.89.1.2", WifiDirect.host, "192.168.0.5", Links.USB).sortedBy { Links.rank(it) }
        // Names and the "Wi-Fi only" pick go by what a link is, whatever its rank.
        assertEquals("Wi-Fi Direct", Links.name(WifiDirect.host))
        assertEquals("Wi-Fi", Links.name("192.168.0.5"))
        assertTrue(Links.isHome("192.168.0.5") && !Links.isHome(WifiDirect.host) && !Links.isHome(Links.USB))
        Links.directFirst = false
        assertEquals(listOf(Links.USB, WifiDirect.host, "192.168.0.5", "100.89.1.2"), near)
        assertEquals("Wi-Fi Direct", Links.name(WifiDirect.host))
        assertEquals("Internet (Tailscale)", Links.name("100.89.1.2"))
        assertEquals("Wi-Fi", Links.name("192.168.0.5"))
        assertTrue("wifidirect" in Links.MODES)
        assertEquals("Wi-Fi Direct only", Links.label("wifidirect"))
    }

    @Test fun wifiDirectCredentials() {
        assertTrue(WifiDirect.valid("DIRECT-PB-AB12", "Abcdefgh12345678Abcdefgh"))
        assertFalse(WifiDirect.valid(null, "Abcdefgh"))
        assertFalse(WifiDirect.valid("DIRECT-PB-AB12", "short"))
        assertFalse(WifiDirect.valid("DIRECT-PB-AB12", "x".repeat(64)))
        assertFalse(WifiDirect.valid("", "Abcdefgh"))
        assertFalse(WifiDirect.valid("x".repeat(33), "Abcdefgh"))
        assertFalse(WifiDirect.valid("DIRECT-PB-AB12", "Abcdefgh\n"))
    }
}
