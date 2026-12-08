package dev.phonebridge

import org.junit.Assert.assertEquals
import org.junit.Test

class NotifyTest {
    @Test fun unescape() {
        // Mirrors the laptop's escape test (notes.rs).
        assertEquals("a\tb\nc\\d\re", NotifyService.unescape("a\\tb\\nc\\\\d\\re"))
        assertEquals("héllo 👋", NotifyService.unescape("héllo 👋"))
        assertEquals("end\\", NotifyService.unescape("end\\"))
    }
}
