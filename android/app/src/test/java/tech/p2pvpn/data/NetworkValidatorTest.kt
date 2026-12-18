package tech.p2pvpn.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NetworkValidatorTest {
    @Test
    fun parsesCidrAndChecksAssignableHosts() {
        val net = NetworkCidr.parse("10.100.0.0/24")
        assertEquals("10.100.0.0/24", net.toString())
        assertTrue(net.assignable("10.100.0.1"))
        assertTrue(net.assignable("10.100.0.254"))
        assertFalse(net.assignable("10.100.0.0"))
        assertFalse(net.assignable("10.100.0.255"))
        assertFalse(net.assignable("10.100.1.1"))
    }

    @Test
    fun parsesFirewallPortSpecs() {
        assertEquals(0 to 0, NetworkCidr.parsePorts(""))
        assertEquals(0 to 0, NetworkCidr.parsePorts("*"))
        assertEquals(22 to 22, NetworkCidr.parsePorts("22"))
        assertEquals(8000 to 8100, NetworkCidr.parsePorts("8000-8100"))
    }

    @Test
    fun extractsInviteAndHubTokensFromSharedChatMessages() {
        val msg = "Hey join my Minecraft server: dpvn:AbCd1234_-xyz== thanks!"
        assertEquals("dpvn:AbCd1234_-xyz==", NetworkCidr.extractInviteToken(msg))
        assertNull(NetworkCidr.extractHubToken(msg))

        val hubMsg = "Hub token dpvnhub:XyZ987_abc-123 ready"
        assertEquals("dpvnhub:XyZ987_abc-123", NetworkCidr.extractHubToken(hubMsg))
        assertNull(NetworkCidr.extractInviteToken(hubMsg))
    }

    @Test
    fun rejectsInvitePrefixedProfileNames() {
        assertTrue(NetworkCidr.validName("Home lab"))
        assertFalse(NetworkCidr.validName("dpvn:abc"))
        assertFalse(NetworkCidr.validName("p2pvpn1:abc"))
        assertFalse(NetworkCidr.validName("dpvnhub:abc"))
        assertFalse(NetworkCidr.validName("   "))
    }
}
