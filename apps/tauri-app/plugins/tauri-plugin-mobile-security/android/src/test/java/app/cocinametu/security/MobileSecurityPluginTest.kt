package app.cocinametu.security

import androidx.biometric.BiometricManager.Authenticators
import org.junit.Assert.assertEquals
import org.junit.Test

class MobileSecurityPluginTest {
    @Test
    fun allowedAuthenticatorsUsesWeakPlusCredentialBeforeApi30() {
        val expectedLegacy = Authenticators.BIOMETRIC_WEAK or Authenticators.DEVICE_CREDENTIAL
        assertEquals(expectedLegacy, allowedAuthenticators(26))
        assertEquals(expectedLegacy, allowedAuthenticators(28))
        assertEquals(expectedLegacy, allowedAuthenticators(29))
    }

    @Test
    fun allowedAuthenticatorsUsesStrongPlusCredentialFromApi30() {
        val expectedModern = Authenticators.BIOMETRIC_STRONG or Authenticators.DEVICE_CREDENTIAL
        assertEquals(expectedModern, allowedAuthenticators(30))
        assertEquals(expectedModern, allowedAuthenticators(35))
    }
}
